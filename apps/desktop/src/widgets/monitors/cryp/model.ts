// CRYP model (SPEC-0021 §4.4, Amendment A3). Pure: no DOM.
//
// "Sentinel Crypto 10" (SNTL10): an equal-weight index of the ten coins of `CRYP_INDEX10`, computed in the
// widget from host data only (no licensed crypto index). Level 1000 at 2026-01-01 00:00 UTC (the close of
// the 2025-12-31 UTC day). Each closed UTC day D moves the level by the equal-weight mean of the members'
// daily returns `close(D) / close(D−1) − 1`; today moves it by the mean of `last / open_utc − 1`.
// A day where any member has no close leaves the index undefined ("—"): members are never dropped silently.
import type { CryptoRow, Series } from "../data/batch-b";

export const INDEX_BASE_MS = Date.parse("2025-12-31T00:00:00Z");
export const INDEX_BASE_LEVEL = 1000;
const DAY = 86_400_000;

export interface IndexLevels {
  /** Level at today's UTC open (the chained close of yesterday). */
  readonly open: number;
  /** Level at the previous UTC-day close (the same instant as `open` for a 24/7 market). */
  readonly prev: number;
  readonly last: number;
}

/** The SNTL10 levels, or null when an input is missing. */
export function sentinelCrypto10(members: readonly string[], rows: ReadonlyMap<string, CryptoRow>, daily: ReadonlyMap<string, Series>, nowMs: number): IndexLevels | null {
  if (members.length === 0) return null;
  const today = nowMs - (nowMs % DAY);
  const closes: Map<number, number>[] = [];
  for (const id of members) {
    const s = daily.get(id);
    if (s === undefined) return null;
    const byDay = new Map<number, number>();
    s.ms.forEach((ms, i) => {
      const c = s.close[i];
      if (c !== undefined && Number.isFinite(c) && c > 0) byDay.set(ms - (ms % DAY), c);
    });
    closes.push(byDay);
  }
  let level = INDEX_BASE_LEVEL;
  for (let d = INDEX_BASE_MS + DAY; d < today; d += DAY) {
    let sum = 0;
    for (const byDay of closes) {
      const c = byDay.get(d);
      const p = byDay.get(d - DAY);
      if (c === undefined || p === undefined) return null;
      sum += c / p - 1;
    }
    level *= 1 + sum / closes.length;
  }
  let sum = 0;
  for (const id of members) {
    const r = rows.get(id);
    if (r === undefined || r.last === null || r.openUtc === null || r.openUtc <= 0) return null;
    sum += r.last / r.openUtc - 1;
  }
  return { open: level, prev: level, last: level * (1 + sum / members.length) };
}

export type CrypView = "standard" | "derivatives";
export type SparkWindow = "1D" | "2D" | "5D";
export const SPARK_WINDOWS: readonly SparkWindow[] = ["1D", "2D", "5D"];

/** The sparkline closes of the last `window` UTC days (15-minute bars). */
export function sparkValues(series: Series | undefined, window: SparkWindow, nowMs: number): number[] {
  if (series === undefined) return [];
  const days = window === "1D" ? 1 : window === "2D" ? 2 : 5;
  const from = nowMs - (nowMs % DAY) - (days - 1) * DAY;
  return series.close.filter((_, i) => (series.ms[i] ?? 0) >= from);
}

/** Net and percent change of `last` versus `base` (null when either is missing or the base is 0). */
export function change(last: number | null, base: number | null): { net: number | null; pct: number | null } {
  if (last === null || base === null || base === 0) return { net: null, pct: null };
  return { net: last - base, pct: (last / base - 1) * 100 };
}

/** Price precision by magnitude (crypto spans 0.1 to 100k). */
export function cryptoDigits(v: number | null): number {
  if (v === null) return 2;
  const a = Math.abs(v);
  return a >= 1000 ? 2 : a >= 1 ? 3 : 5;
}

/** Human reason for an empty row. */
export function reasonText(reason: string | null): string {
  switch (reason) {
    case null:
      return "Waiting for the first quote";
    case "NO_SOURCE":
      return "No source configured for this venue";
    case "NOT_KNOWN_AS_OF":
      return "Not known at the requested time";
    case "RATE_LIMITED":
      return "Venue rate limit: retrying";
    default:
      return `Venue unavailable (${reason})`;
  }
}
