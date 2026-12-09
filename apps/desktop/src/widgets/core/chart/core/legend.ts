// Crosshair legend formatting (SPEC-0008 §4.4 "Crosshair legend", §4.4.1). Pure: no DOM, no chart
// library. A missing value shows "—" (never 0). W/M dates are UTC ("Week of Nov 02" /
// "Nov 2026"); D dates are UTC; intraday labels are formatted in an IANA zone through Intl.
import { barRole, type ColorRole } from "./series";
import type { Bars, ChartInterval } from "./types";

/** The glyph shown for a missing value. */
export const MISSING = "—";

export interface LegendOptions {
  /** IANA zone for intraday labels (the exchange's zone); default `UTC`. */
  readonly timeZone?: string;
  /** Fraction digits of O/H/L/C and the net change; default 2. */
  readonly priceDecimals?: number;
}

export interface Legend {
  /** Bar date label: `Week of Nov 02` (W), `Nov 2026` (M), `Nov 02, 2026` (D), `Nov 02, 2026 10:45` (intraday). */
  readonly date: string;
  /** W/M only: UTC date (`Nov 11`) of the last daily bar merged (`lastTime`); otherwise null. */
  readonly lastDate: string | null;
  readonly o: string;
  readonly h: string;
  readonly l: string;
  readonly c: string;
  readonly v: string;
  /** Net change of the close vs the previous bar's close (signed), `—` when either is missing. */
  readonly change: string;
  /** Percent change vs the previous bar's close (signed, 2 dp + `%`), `—` when missing or the base is 0. */
  readonly changePct: string;
  /** Direction of the hovered bar (§4.4.4 Volume rule), for colouring. */
  readonly role: ColorRole;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

const priceFormats = new Map<string, Intl.NumberFormat>();
function numberFormat(decimals: number, signed: boolean): Intl.NumberFormat {
  const key = `${decimals}|${signed ? 1 : 0}`;
  let f = priceFormats.get(key);
  if (f === undefined) {
    f = new Intl.NumberFormat("en-US", {
      minimumFractionDigits: decimals,
      maximumFractionDigits: decimals,
      ...(signed ? { signDisplay: "exceptZero" as const } : {}),
    });
    priceFormats.set(key, f);
  }
  return f;
}

function finite(v: number | undefined): v is number {
  return v !== undefined && Number.isFinite(v);
}

function clampDecimals(d: number | undefined): number {
  if (d === undefined || !Number.isFinite(d)) return 2;
  return Math.min(10, Math.max(0, Math.round(d)));
}

/** `2,345.00`; `—` when missing. */
export function formatPrice(v: number | undefined, decimals = 2): string {
  return finite(v) ? numberFormat(clampDecimals(decimals), false).format(v) : MISSING;
}

/** Signed `+1.25` / `-0.50` / `0.00`; `—` when missing. */
export function formatSigned(v: number | undefined, decimals = 2): string {
  return finite(v) ? numberFormat(clampDecimals(decimals), true).format(v) : MISSING;
}

const VOLUME_UNITS = [
  { div: 1e12, suffix: "T" },
  { div: 1e9, suffix: "B" },
  { div: 1e6, suffix: "M" },
  { div: 1e3, suffix: "K" },
] as const;

/** Compact volume (`213.4M`, `12.0K`, `950`); `—` when missing. A real 0 shows `0`. */
export function formatVolume(v: number | undefined): string {
  if (!finite(v)) return MISSING;
  const abs = Math.abs(v);
  if (abs < 1e3) return numberFormat(abs === Math.trunc(abs) ? 0 : 2, false).format(v);
  for (let u = VOLUME_UNITS.length - 1; u >= 0; u--) {
    const unit = VOLUME_UNITS[u] as (typeof VOLUME_UNITS)[number];
    const next = VOLUME_UNITS[u - 1];
    const scaled = Math.round((abs / unit.div) * 10) / 10;
    if (scaled < 1000 || next === undefined) {
      return `${v < 0 ? "-" : ""}${scaled.toFixed(1)}${unit.suffix}`;
    }
  }
  return MISSING; // unreachable
}

function utcParts(t: number): { y: number; m: number; d: number } {
  const dt = new Date(t * 1000);
  return { y: dt.getUTCFullYear(), m: dt.getUTCMonth(), d: dt.getUTCDate() };
}

const pad2 = (n: number): string => (n < 10 ? `0${n}` : String(n));

/** `Nov 02` (UTC). */
function monDd(t: number): string {
  const { m, d } = utcParts(t);
  return `${MONTHS[m] ?? ""} ${pad2(d)}`;
}

const zoneFormats = new Map<string, Intl.DateTimeFormat>();
function zoneFormat(timeZone: string): Intl.DateTimeFormat {
  let f = zoneFormats.get(timeZone);
  if (f === undefined) {
    const opts: Intl.DateTimeFormatOptions = {
      year: "numeric",
      month: "short",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    };
    try {
      f = new Intl.DateTimeFormat("en-US", { ...opts, timeZone });
    } catch {
      // Unknown zone: fall back to UTC rather than failing the legend.
      f = new Intl.DateTimeFormat("en-US", { ...opts, timeZone: "UTC" });
    }
    zoneFormats.set(timeZone, f);
  }
  return f;
}

/** Date label of a bar time for an interval (see `Legend.date`); `—` when the time is missing. */
export function formatBarDate(t: number | undefined, interval: ChartInterval, timeZone = "UTC"): string {
  if (!finite(t)) return MISSING;
  switch (interval) {
    case "W":
      return `Week of ${monDd(t)}`;
    case "M": {
      const { y, m } = utcParts(t);
      return `${MONTHS[m] ?? ""} ${y}`;
    }
    case "D": {
      const { y } = utcParts(t);
      return `${monDd(t)}, ${y}`;
    }
    default: {
      let mon = "";
      let day = "";
      let year = "";
      let hour = "";
      let minute = "";
      for (const p of zoneFormat(timeZone).formatToParts(new Date(t * 1000))) {
        if (p.type === "month") mon = p.value;
        else if (p.type === "day") day = p.value;
        else if (p.type === "year") year = p.value;
        else if (p.type === "hour") hour = p.value;
        else if (p.type === "minute") minute = p.value;
      }
      return `${mon} ${day}, ${year} ${hour}:${minute}`;
    }
  }
}

/** Legend strings of bar i; `null` when i is not a bar index. */
export function legendFor(bars: Bars, i: number, interval: ChartInterval, opts: LegendOptions = {}): Legend | null {
  if (!Number.isInteger(i) || i < 0 || i >= bars.length) return null;
  const dec = clampDecimals(opts.priceDecimals);
  const c = bars.close[i];
  const prev = i > 0 ? bars.close[i - 1] : undefined;
  const change = finite(c) && finite(prev) ? c - prev : Number.NaN;
  const pct = finite(c) && finite(prev) && prev !== 0 ? (change / prev) * 100 : Number.NaN;
  const lastT = bars.lastTime?.[i];
  return {
    date: formatBarDate(bars.time[i], interval, opts.timeZone ?? "UTC"),
    lastDate: (interval === "W" || interval === "M") && finite(lastT) ? monDd(lastT) : null,
    o: formatPrice(bars.open[i], dec),
    h: formatPrice(bars.high[i], dec),
    l: formatPrice(bars.low[i], dec),
    c: formatPrice(c, dec),
    v: formatVolume(bars.volume[i]),
    change: formatSigned(change, dec),
    changePct: Number.isNaN(pct) ? MISSING : `${formatSigned(pct, 2)}%`,
    role: barRole(bars, i),
  };
}
