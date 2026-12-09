// Seeded DEMO fixtures (SPEC-0008 §4.6): OHLCV for every C2 interval, the five core C1 datasets
// (SPEC-0011 §4.8.4 schemas) and quote snapshots. mulberry32 seeded with FNV-1a of `dataset|key`,
// anchored on the demo instant 2026-12-07T15:45:01Z. Equal inputs give byte-identical buffers.
// Pure: no DOM, no clock.
import type { OhlcvInterval, PriceAdjustmentMode } from "../../../registry/contracts";
import type { Bars } from "../chart/core/types";
import { allocBars } from "../chart/core/types";
import type { QuoteRow } from "./arrow";
import { encodeOhlcv, encodeRows } from "./arrow";
import {
  DATASET_EPS,
  DATASET_PROFILE,
  DATASET_RATINGS,
  DATASET_SCHEMAS,
  DATASET_SESSION_REF,
  DATASET_SNAPSHOT,
} from "./datasets";
import type { CoreDatasetId } from "./datasets";
import type { DemoSecurity } from "./demo-securities";
import { FIGI_RE, majorCurrency, resolveDemoSecurity } from "./demo-securities";
import { fnv1a32, gaussian, mulberry32, seedFor } from "./rng";
import { DEMO_INSTANT_MS } from "./types";

const DAY_S = 86_400;
const DAY_MS = DAY_S * 1000;
const FIRST_SESSION_S = Date.UTC(1990, 0, 2) / 1000;
/** UTC midnight of the demo session date (2026-12-07). */
const DEMO_SESSION_S = Math.floor(DEMO_INSTANT_MS / DAY_MS) * DAY_S;

/** Facts in the reference fixtures are known at this time (before the demo instant). */
export const DEMO_FACTS_KNOWN_AT = "2026-11-20T21:00:00Z";
export const DEMO_SOURCE = "demo";
/** Provenance of BYOK-only reference fields, left null in the fixtures (§4.6). */
export const BYOK_FUNDAMENTALS_SOURCE = "Requires EODHD Fundamentals (BYOK)";

// ---------------------------------------------------------------------------------------------
// Calendar and sessions

function weekday(s: number): number {
  return new Date(s * 1000).getUTCDay();
}

function isoDate(s: number): string {
  return new Date(s * 1000).toISOString().slice(0, 10);
}

/** n-th (1-based) or last (n = -1) given weekday of a month, as a UTC day number (days since epoch). */
function nthWeekdayDay(year: number, month: number, dow: number, n: number): number {
  if (n > 0) {
    const first = Date.UTC(year, month, 1) / DAY_MS;
    const off = (dow - new Date(first * DAY_MS).getUTCDay() + 7) % 7;
    return first + off + (n - 1) * 7;
  }
  const last = Date.UTC(year, month + 1, 0) / DAY_MS;
  const off = (new Date(last * DAY_MS).getUTCDay() - dow + 7) % 7;
  return last - off;
}

interface SessionSpec {
  /** Local open and session length in minutes. */
  readonly openMin: number;
  readonly minutes: number;
  /** UTC offset in minutes for a session date (UTC midnight seconds). */
  offsetMin(dateS: number): number;
}

const NY: SessionSpec = {
  openMin: 9 * 60 + 30,
  minutes: 390,
  offsetMin(dateS) {
    const y = new Date(dateS * 1000).getUTCFullYear();
    const day = dateS / DAY_S;
    // US DST: second Sunday of March to first Sunday of November.
    return day >= nthWeekdayDay(y, 2, 0, 2) && day < nthWeekdayDay(y, 10, 0, 1) ? -240 : -300;
  },
};
const SAO_PAULO: SessionSpec = { openMin: 10 * 60, minutes: 420, offsetMin: () => -180 };
const LONDON: SessionSpec = {
  openMin: 8 * 60,
  minutes: 510,
  offsetMin(dateS) {
    const y = new Date(dateS * 1000).getUTCFullYear();
    const day = dateS / DAY_S;
    // UK summer time: last Sunday of March to last Sunday of October.
    return day >= nthWeekdayDay(y, 2, 0, -1) && day < nthWeekdayDay(y, 9, 0, -1) ? 60 : 0;
  },
};

function sessionSpec(sec: DemoSecurity): SessionSpec {
  return sec.country === "BR" ? SAO_PAULO : sec.country === "GB" ? LONDON : NY;
}

/** UTC epoch seconds of the session open on `dateS`. */
function sessionOpenS(spec: SessionSpec, dateS: number): number {
  return dateS + (spec.openMin - spec.offsetMin(dateS)) * 60;
}

/** Minute bars of the demo session that have opened by the demo instant (≥ 1, ≤ session length). */
function demoSessionMinutes(spec: SessionSpec): number {
  const open = sessionOpenS(spec, DEMO_SESSION_S);
  const elapsed = Math.floor((DEMO_INSTANT_MS / 1000 - open) / 60) + 1;
  return Math.max(1, Math.min(spec.minutes, elapsed));
}

/** Weekday session dates (UTC midnight seconds) from 1990-01-02 through the demo session. */
function sessionDates(): Float64Array {
  const out: number[] = [];
  for (let s = FIRST_SESSION_S; s <= DEMO_SESSION_S; s += DAY_S) {
    const d = weekday(s);
    if (d !== 0 && d !== 6) out.push(s);
  }
  return Float64Array.from(out);
}

// ---------------------------------------------------------------------------------------------
// Rounding

function roundPrice(p: number): number {
  const k = p >= 1 ? 100 : 10_000;
  return Math.round(p * k) / k;
}

// ---------------------------------------------------------------------------------------------
// Intraday generator (one session; a Brownian bridge from the daily open to the daily close that
// touches the daily high and low)

interface SessionDay {
  readonly dateS: number;
  readonly open: number;
  readonly high: number;
  readonly low: number;
  readonly close: number;
  readonly fullVolume: number;
}

/** Per-minute volume of a full session (U-shaped), deterministic per FIGI and date. */
function minuteVolumes(figi: string, dateS: number, minutes: number, fullVolume: number): Float64Array {
  const rand = mulberry32(seedFor("vol.1m", `${figi}|${isoDate(dateS)}`));
  const w = new Float64Array(minutes);
  let sum = 0;
  for (let j = 0; j < minutes; j++) {
    const x = (j + 0.5) / minutes;
    const u = 1 + 2.5 * (x - 0.5) * (x - 0.5) * 4;
    const v = u * Math.exp(0.3 * gaussian(rand));
    w[j] = v;
    sum += v;
  }
  for (let j = 0; j < minutes; j++) w[j] = Math.round((fullVolume * (w[j] ?? 0)) / sum);
  return w;
}

/** `n` one-minute bars of a session (n ≤ session length); bar j opens at session open + j min. */
function sessionMinuteBars(figi: string, spec: SessionSpec, day: SessionDay, n: number): Bars {
  const bars = allocBars(n);
  const rand = mulberry32(seedFor("ohlcv.1m", `${figi}|${isoDate(day.dateS)}`));
  const lo0 = Math.log(day.open);
  const lc = Math.log(day.close);
  const lh = Math.log(day.high);
  const ll = Math.log(day.low);
  // Brownian path w[0..n], bridged to 0 at both ends.
  const w = new Float64Array(n + 1);
  for (let j = 1; j <= n; j++) w[j] = (w[j - 1] ?? 0) + gaussian(rand);
  const wn = w[n] ?? 0;
  const dev = new Float64Array(n + 1);
  let up = Number.POSITIVE_INFINITY;
  let down = Number.POSITIVE_INFINITY;
  for (let j = 0; j <= n; j++) {
    const d = (w[j] ?? 0) - (j / n) * wn;
    dev[j] = d;
    const lin = lo0 + (j / n) * (lc - lo0);
    if (d > 1e-12) up = Math.min(up, (lh - lin) / d);
    if (d < -1e-12) down = Math.min(down, (lin - ll) / -d);
  }
  if (!Number.isFinite(up)) up = 0;
  if (!Number.isFinite(down)) down = 0;
  const px = new Float64Array(n + 1);
  for (let j = 0; j <= n; j++) {
    const d = dev[j] ?? 0;
    const lin = lo0 + (j / n) * (lc - lo0);
    px[j] = roundPrice(Math.exp(lin + d * (d > 0 ? up : down)));
  }
  px[0] = day.open;
  px[n] = day.close;
  const vols = minuteVolumes(figi, day.dateS, spec.minutes, day.fullVolume);
  const openS = sessionOpenS(spec, day.dateS);
  for (let j = 0; j < n; j++) {
    const o = px[j] ?? Number.NaN;
    const c = px[j + 1] ?? Number.NaN;
    const wig = Math.abs(gaussian(rand)) * 0.0006;
    bars.time[j] = openS + j * 60;
    bars.open[j] = o;
    bars.close[j] = c;
    bars.high[j] = Math.min(day.high, Math.max(o, c, roundPrice(Math.max(o, c) * (1 + wig))));
    bars.low[j] = Math.max(day.low, Math.min(o, c, roundPrice(Math.min(o, c) * (1 - wig))));
    bars.volume[j] = vols[j] ?? Number.NaN;
  }
  return bars;
}

// ---------------------------------------------------------------------------------------------
// Daily generator

interface DailySeries {
  readonly sec: DemoSecurity;
  readonly spec: SessionSpec;
  /** Raw daily bars; the last bar is the demo session up to the demo instant. */
  readonly bars: Bars;
  /** Full-session volume per bar (equals `volume` except on the demo session). */
  readonly fullVolume: Float64Array;
}

const dailyMemo = new Map<string, DailySeries>();
const DAILY_MEMO_MAX = 64;

function dailySeries(figi: string, symbol: string | undefined): DailySeries {
  const sec = resolveDemoSecurity(figi, symbol);
  const memoKey = `${figi}|${sec.symbol}|${sec.basePrice}`;
  const hit = dailyMemo.get(memoKey);
  if (hit !== undefined) return hit;

  const dates = sessionDates();
  const n = dates.length;
  const rand = mulberry32(seedFor("ohlcv.1d", figi));
  // Log price = linear trend + mean-reverting deviation, bridged so the last close is basePrice.
  const startRatio = 0.03 + (fnv1a32(`start|${figi}`) % 1000) / 4000;
  const lEnd = Math.log(sec.basePrice);
  const lStart = Math.log(sec.basePrice * startRatio);
  const dev = new Float64Array(n);
  for (let i = 1; i < n; i++) dev[i] = (dev[i - 1] ?? 0) * 0.996 + 0.017 * gaussian(rand);
  const devEnd = dev[n - 1] ?? 0;
  const bars = allocBars(n);
  const fullVolume = new Float64Array(n);
  const baseVol = sec.sharesOut * 0.006;
  let prevClose = Number.NaN;
  for (let i = 0; i < n; i++) {
    const f = n === 1 ? 1 : i / (n - 1);
    const close = i === n - 1 ? sec.basePrice : roundPrice(Math.exp(lStart + f * (lEnd - lStart) + (dev[i] ?? 0) - f * devEnd));
    const ref = Number.isNaN(prevClose) ? close : prevClose;
    const open = roundPrice(ref * Math.exp(0.006 * gaussian(rand)));
    const high = roundPrice(Math.max(open, close) * Math.exp(Math.abs(gaussian(rand)) * 0.009 + 0.001));
    const low = roundPrice(Math.min(open, close) * Math.exp(-Math.abs(gaussian(rand)) * 0.009 - 0.001));
    const vol = Math.round(baseVol * (0.35 + 0.65 * f) * Math.exp(0.35 * gaussian(rand)));
    bars.time[i] = dates[i] ?? Number.NaN;
    bars.open[i] = open;
    bars.high[i] = Math.max(high, open, close);
    bars.low[i] = Math.min(low, open, close);
    bars.close[i] = close;
    bars.volume[i] = vol;
    fullVolume[i] = vol;
    prevClose = close;
  }
  const spec = sessionSpec(sec);
  // The demo session holds only the minutes opened by the demo instant: its volume is their sum.
  const last = n - 1;
  const lastDate = dates[last] ?? DEMO_SESSION_S;
  if (lastDate === DEMO_SESSION_S) {
    const vols = minuteVolumes(figi, lastDate, spec.minutes, fullVolume[last] ?? 0);
    const m = demoSessionMinutes(spec);
    let v = 0;
    for (let j = 0; j < m; j++) v += vols[j] ?? 0;
    bars.volume[last] = v;
  }
  const series: DailySeries = { sec, spec, bars, fullVolume };
  if (dailyMemo.size >= DAILY_MEMO_MAX) {
    const oldest = dailyMemo.keys().next().value;
    if (oldest !== undefined) dailyMemo.delete(oldest);
  }
  dailyMemo.set(memoKey, series);
  return series;
}

/** Total-return factor of daily bar i of n (≈ 1 % a year of reinvested dividends; 1 on the last bar). */
function trFactor(i: number, n: number): number {
  return Math.exp(-(n - 1 - i) * 0.00004);
}

function copyBars(src: Bars, priceFactor?: (i: number) => number): Bars {
  const out = allocBars(src.length);
  out.time.set(src.time);
  out.volume.set(src.volume);
  for (let i = 0; i < src.length; i++) {
    const k = priceFactor === undefined ? 1 : priceFactor(i);
    out.open[i] = k === 1 ? (src.open[i] ?? Number.NaN) : roundPrice((src.open[i] ?? Number.NaN) * k);
    out.high[i] = k === 1 ? (src.high[i] ?? Number.NaN) : roundPrice((src.high[i] ?? Number.NaN) * k);
    out.low[i] = k === 1 ? (src.low[i] ?? Number.NaN) : roundPrice((src.low[i] ?? Number.NaN) * k);
    out.close[i] = k === 1 ? (src.close[i] ?? Number.NaN) : roundPrice((src.close[i] ?? Number.NaN) * k);
  }
  return out;
}

export interface DemoSeriesOptions {
  readonly mode?: PriceAdjustmentMode;
}

/**
 * Weekday daily bars (time = UTC midnight of the session date) from 1990-01-02 through the demo
 * session 2026-12-07, whose bar aggregates the minutes opened by the demo instant. The last close
 * is the security's base price. `SplitAdjusted` equals `Raw` (the demo has no splits);
 * `TotalReturn` scales prices by a reinvested-dividend factor. A fresh copy on every call.
 */
export function demoDaily(figi: string, symbol?: string, opts: DemoSeriesOptions = {}): Bars {
  const { bars } = dailySeries(figi, symbol);
  const n = bars.length;
  return opts.mode === "TotalReturn" ? copyBars(bars, (i) => trFactor(i, n)) : copyBars(bars);
}

/** The security the fixtures use for a FIGI (directory entry, symbol entry or generic profile). */
export function demoSecurityFor(figi: string, symbol?: string): DemoSecurity {
  return dailySeries(figi, symbol).sec;
}

// ---------------------------------------------------------------------------------------------
// Intraday series and resampling

/** Sessions generated per intraday interval ('1m': the demo session plus the previous 4, for GIP5). */
const INTRADAY_SESSIONS: Readonly<Record<string, number>> = { "1m": 5, "5m": 10, "15m": 20, "30m": 40, "1h": 60, "4h": 120 };
const INTRADAY_STEP_MIN: Readonly<Record<string, number>> = { "1m": 1, "5m": 5, "15m": 15, "30m": 30, "1h": 60, "4h": 240 };

function intradayBars(figi: string, symbol: string | undefined, interval: OhlcvInterval, mode: PriceAdjustmentMode | undefined): Bars {
  const { spec, bars: daily, fullVolume } = dailySeries(figi, symbol);
  const sessions = Math.min(INTRADAY_SESSIONS[interval] ?? 5, daily.length);
  const step = INTRADAY_STEP_MIN[interval] ?? 1;
  const n = daily.length;
  const parts: Bars[] = [];
  let total = 0;
  for (let i = n - sessions; i < n; i++) {
    const dateS = daily.time[i] ?? Number.NaN;
    const k = mode === "TotalReturn" ? trFactor(i, n) : 1;
    const day: SessionDay = {
      dateS,
      open: daily.open[i] ?? Number.NaN,
      high: daily.high[i] ?? Number.NaN,
      low: daily.low[i] ?? Number.NaN,
      close: daily.close[i] ?? Number.NaN,
      fullVolume: fullVolume[i] ?? 0,
    };
    const minutes = dateS === DEMO_SESSION_S ? demoSessionMinutes(spec) : spec.minutes;
    let m = sessionMinuteBars(figi, spec, day, minutes);
    if (k !== 1) m = copyBars(m, () => k);
    const agg = step === 1 ? m : aggregateMinutes(m, sessionOpenS(spec, dateS), step);
    parts.push(agg);
    total += agg.length;
  }
  const out = allocBars(total);
  let at = 0;
  for (const p of parts) {
    out.time.set(p.time, at);
    out.open.set(p.open, at);
    out.high.set(p.high, at);
    out.low.set(p.low, at);
    out.close.set(p.close, at);
    out.volume.set(p.volume, at);
    at += p.length;
  }
  return out;
}

/** Aggregate one session's minute bars into `step`-minute bars aligned on the session open. */
function aggregateMinutes(m: Bars, openS: number, step: number): Bars {
  const buckets = m.length === 0 ? 0 : Math.floor(((m.time[m.length - 1] ?? openS) - openS) / 60 / step) + 1;
  const out = allocBars(buckets);
  for (let j = 0; j < m.length; j++) {
    const b = Math.floor(((m.time[j] ?? openS) - openS) / 60 / step);
    mergeInto(out, b, openS + b * step * 60, m, j);
  }
  return out;
}

/** Merge bar j of `src` into bucket b of `dst` (first open, max high, min low, last close, sum volume). */
function mergeInto(dst: Bars, b: number, time: number, src: Bars, j: number): void {
  if (Number.isNaN(dst.time[b] ?? Number.NaN)) {
    dst.time[b] = time;
    dst.open[b] = src.open[j] ?? Number.NaN;
    dst.high[b] = src.high[j] ?? Number.NaN;
    dst.low[b] = src.low[j] ?? Number.NaN;
    dst.close[b] = src.close[j] ?? Number.NaN;
    dst.volume[b] = src.volume[j] ?? Number.NaN;
    return;
  }
  dst.high[b] = Math.max(dst.high[b] ?? Number.NaN, src.high[j] ?? Number.NaN);
  dst.low[b] = Math.min(dst.low[b] ?? Number.NaN, src.low[j] ?? Number.NaN);
  dst.close[b] = src.close[j] ?? Number.NaN;
  dst.volume[b] = (dst.volume[b] ?? 0) + (src.volume[j] ?? 0);
}

/** Resample daily bars into weeks (Monday) or months (the 1st), UTC. */
function resampleDaily(d: Bars, unit: "1w" | "1mo"): Bars {
  const keys = new Float64Array(d.length);
  let buckets = 0;
  let prev = Number.NaN;
  for (let i = 0; i < d.length; i++) {
    const t = d.time[i] ?? 0;
    let key: number;
    if (unit === "1w") {
      key = t - ((weekday(t) + 6) % 7) * DAY_S;
    } else {
      const dt = new Date(t * 1000);
      key = Date.UTC(dt.getUTCFullYear(), dt.getUTCMonth(), 1) / 1000;
    }
    keys[i] = key;
    if (key !== prev) buckets++;
    prev = key;
  }
  const out = allocBars(buckets);
  let b = -1;
  prev = Number.NaN;
  for (let i = 0; i < d.length; i++) {
    const key = keys[i] ?? 0;
    if (key !== prev) b++;
    prev = key;
    mergeInto(out, b, key, d, i);
  }
  return out;
}

function sliceByTime(bars: Bars, startNs: bigint | undefined, endNs: bigint | undefined): Bars {
  if (startNs === undefined && endNs === undefined) return bars;
  const lo = startNs === undefined ? Number.NEGATIVE_INFINITY : Number(startNs / 1_000_000n) / 1000;
  const hi = endNs === undefined ? Number.POSITIVE_INFINITY : Number(endNs / 1_000_000n) / 1000;
  let a = 0;
  while (a < bars.length && (bars.time[a] ?? 0) < lo) a++;
  let z = bars.length;
  while (z > a && (bars.time[z - 1] ?? 0) > hi) z--;
  const out = allocBars(Math.max(0, z - a));
  out.time.set(bars.time.subarray(a, z));
  out.open.set(bars.open.subarray(a, z));
  out.high.set(bars.high.subarray(a, z));
  out.low.set(bars.low.subarray(a, z));
  out.close.set(bars.close.subarray(a, z));
  out.volume.set(bars.volume.subarray(a, z));
  return out;
}

export interface DemoOhlcvOptions {
  readonly symbol?: string;
  /** Inclusive bounds on the bar open time, UTC ns. */
  readonly startNs?: bigint;
  readonly endNs?: bigint;
  readonly mode?: PriceAdjustmentMode;
}

/** Demo bars for any interval as typed columns (see `demoOhlcv`). */
export function demoOhlcvBars(figi: string, interval: OhlcvInterval = "1d", opts: DemoOhlcvOptions = {}): Bars {
  let bars: Bars;
  if (interval === "1d" || interval === "1w" || interval === "1mo") {
    const daily = demoDaily(figi, opts.symbol, opts.mode === undefined ? {} : { mode: opts.mode });
    bars = interval === "1d" ? daily : resampleDaily(daily, interval);
  } else {
    bars = intradayBars(figi, opts.symbol, interval, opts.mode);
  }
  return sliceByTime(bars, opts.startNs, opts.endNs);
}

/**
 * Demo OHLCV as a canonical Arrow buffer (timestamp_ns Int64 UTC, open/high/low/close/volume
 * Float64). '1m' = the demo session up to the demo instant plus the previous 4 sessions;
 * '5m'..'4h' aggregate the same minute generator over more sessions, aligned on the session open;
 * '1d' = `demoDaily`; '1w'/'1mo' resample it. Byte-identical for equal inputs.
 */
export function demoOhlcv(figi: string, interval: OhlcvInterval = "1d", opts: DemoOhlcvOptions = {}): ArrayBuffer {
  return encodeOhlcv(demoOhlcvBars(figi, interval, opts));
}

// ---------------------------------------------------------------------------------------------
// Quotes

export interface DemoQuoteOptions {
  readonly symbol?: string;
  /** Last price; defaults to the final demo close. */
  readonly last?: number;
  /** Volume added to the demo session's volume. */
  readonly extraVolume?: number;
}

/** Round to the security's tick. */
export function roundToTick(p: number, tick: number): number {
  return Math.round(Math.round(p / tick) * tick * 10_000) / 10_000;
}

/** A quote snapshot consistent with the daily series: last = final close unless given. */
export function demoQuote(figi: string, nowMs: number, opts: DemoQuoteOptions = {}): QuoteRow {
  const { sec, bars } = dailySeries(figi, opts.symbol);
  const lastClose = bars.close[bars.length - 1] ?? sec.basePrice;
  const last = opts.last ?? lastClose;
  const rand = mulberry32(seedFor("market:quote", `${figi}|${Math.floor(nowMs)}`));
  const ticks = 1 + Math.floor(rand() * 3);
  const bid = roundToTick(last - ticks * sec.tick * 0.5, sec.tick);
  const ask = roundToTick(Math.max(bid + sec.tick, last + ticks * sec.tick * 0.5), sec.tick);
  const lot = sec.country === "BR" ? 100 : 1;
  return {
    figi,
    tsNs: nowMs * 1_000_000,
    bid,
    ask,
    last,
    bidSize: (1 + Math.floor(rand() * 40)) * 100 * lot,
    askSize: (1 + Math.floor(rand() * 40)) * 100 * lot,
    volume: (bars.volume[bars.length - 1] ?? 0) + (opts.extraVolume ?? 0),
  };
}

// ---------------------------------------------------------------------------------------------
// Reference datasets (SPEC-0011 §4.8.4 schemas)

function luhnDigits(digits: string): number {
  let sum = 0;
  for (let i = 0; i < digits.length; i++) {
    let v = digits.charCodeAt(digits.length - 1 - i) - 48;
    if (i % 2 === 0) {
      v *= 2;
      if (v > 9) v -= 9;
    }
    sum += v;
  }
  return (10 - (sum % 10)) % 10;
}

function alnumToDigits(s: string): string {
  let out = "";
  for (const ch of s) {
    const c = ch.charCodeAt(0);
    out += c >= 48 && c <= 57 ? ch : String(c - 55);
  }
  return out;
}

function hashDigits(seed: string, count: number): string {
  const rand = mulberry32(fnv1a32(seed));
  let out = "";
  for (let i = 0; i < count; i++) out += String(Math.floor(rand() * 10));
  return out;
}

/** Synthetic ISIN with a valid check digit (`<CC>9` + 8 digits + check). */
function demoIsin(sec: DemoSecurity): string {
  const body = `${sec.country}9${hashDigits(`isin|${sec.symbol}`, 8)}`;
  return `${body}${luhnDigits(alnumToDigits(body))}`;
}

/** Synthetic LEI (ISO 17442 shape, mod-97 check digits). */
function demoLei(sec: DemoSecurity): string {
  const body = `9DEM00${hashDigits(`lei|${sec.symbol}`, 12)}`;
  const mod = Number(BigInt(alnumToDigits(`${body}00`)) % 97n);
  return `${body}${String(98 - mod).padStart(2, "0")}`;
}

/** Synthetic CNPJ with valid check digits, formatted `NN.NNN.NNN/0001-NN`. */
function demoCnpj(sec: DemoSecurity): string {
  const base = `${hashDigits(`cnpj|${sec.symbol}`, 8)}0001`;
  const dv = (s: string): number => {
    const w = s.length === 12 ? [5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2] : [6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    let sum = 0;
    for (let i = 0; i < s.length; i++) sum += (s.charCodeAt(i) - 48) * (w[i] ?? 0);
    const r = sum % 11;
    return r < 2 ? 0 : 11 - r;
  };
  const d1 = dv(base);
  const d2 = dv(`${base}${d1}`);
  const all = `${base}${d1}${d2}`;
  return `${all.slice(0, 2)}.${all.slice(2, 5)}.${all.slice(5, 8)}/${all.slice(8, 12)}-${all.slice(12)}`;
}

const isGeneric = (sec: DemoSecurity): boolean => sec.name.endsWith(" demo company");

function asOfAllows(knownAtIso: string, asOfUtc: string | undefined): boolean {
  if (asOfUtc === undefined) return true;
  const a = Date.parse(asOfUtc);
  return Number.isNaN(a) || Date.parse(knownAtIso) <= a;
}

export interface DemoDatasetOptions {
  readonly symbol?: string;
  /** D3 cutoff: rows known after it are omitted (an unparsable value applies no cutoff). */
  readonly asOfUtc?: string;
}

/** `ref.profile` row for a FIGI. CEO and every personal name are withheld in the demo. */
export function demoProfileRow(figi: string, opts: DemoDatasetOptions = {}): Record<string, string | number | boolean | null> {
  const sec = demoSecurityFor(figi, opts.symbol);
  const generic = isGeneric(sec);
  const city = sec.country === "BR" ? "Cidade Demo" : sec.country === "GB" ? "Demo Town" : "Demo City";
  const n = 100 + (fnv1a32(`addr|${sec.symbol}`) % 800);
  return {
    figi,
    name: sec.name,
    asset_class: sec.assetClass,
    exchange_mic: sec.exchangeMic,
    currency: sec.currency,
    website: generic ? null : `https://example.com/demo/${sec.symbol.toLowerCase()}`,
    address: generic ? null : `${n} Demo Avenue, ${city}, ${sec.country}`,
    ceo: generic ? null : "CEO name withheld in demo",
    description: sec.description,
    employees: generic ? null : sec.employees,
    fiscal_year_end_month: sec.fiscalYearEndMonth,
    isin: generic ? null : demoIsin(sec),
    lei: generic ? null : demoLei(sec),
    lei_parent_reported: generic ? null : sec.leiParentReported,
    cik: !generic && sec.country === "US" ? `00099${hashDigits(`cik|${sec.symbol}`, 5)}` : null,
    cnpj: sec.country === "BR" ? demoCnpj(sec) : null,
    opendata_id: generic ? null : `OD-DEMO-${hashDigits(`od|${sec.symbol}`, 8)}`,
    source: DEMO_SOURCE,
    known_at_utc: DEMO_FACTS_KNOWN_AT,
  };
}

interface SnapshotSpec {
  readonly value: number | null;
  readonly text?: string | null;
  readonly unit: string | null;
  readonly formula?: string;
}

/** `ref.snapshot` rows, one per §4.8.4 field in order. BYOK-only fields are null with their provenance. */
export function demoSnapshotRows(figi: string, opts: DemoDatasetOptions = {}): Record<string, string | number | null>[] {
  const sec = demoSecurityFor(figi, opts.symbol);
  const rand = mulberry32(seedFor(DATASET_SNAPSHOT, figi));
  const ccy = majorCurrency(sec.currency);
  const k = ccy === sec.currency ? 1 : 0.01;
  const price = sec.basePrice * k;
  const mcap = price * sec.sharesOut;
  const r2 = (x: number): number => Math.round(x * 100) / 100;
  const big = (x: number): number => Math.round(x / 1000) * 1000;
  const ps = 2 + rand() * 20;
  const pb = 1.5 + rand() * 25;
  const margin = 0.2 + rand() * 0.4;
  const pe = 14 + rand() * 40;
  const yld = 0.002 + rand() * 0.035;
  const revenue = big(mcap / ps);
  const epsTtm = r2(price / pe);
  const dps = r2(price * yld);
  const exDiv = new Date(Date.UTC(2026, 10, 10 + Math.floor(rand() * 15)));
  const payDay = new Date(exDiv.getTime() + (14 + Math.floor(rand() * 14)) * DAY_MS);
  const byok: SnapshotSpec = { value: null, unit: null };
  const spec: Record<string, SnapshotSpec> = {
    float_shares: byok,
    insiders_pct: byok,
    institutions_pct: byok,
    shares_out: { value: sec.sharesOut, unit: "shares" },
    revenue_ttm: { value: revenue, unit: ccy },
    book_value: { value: big(mcap / pb), unit: ccy },
    ebitda_ttm: { value: big(revenue * margin), unit: ccy },
    net_debt: { value: big(mcap * (rand() * 0.2 - 0.08)), unit: ccy },
    eps_ttm: { value: epsTtm, unit: ccy },
    eps_fwd: byok,
    dps_ttm: { value: dps, unit: ccy },
    dps_fwd: { value: r2(dps * 1.05), unit: ccy },
    yld_5y_avg_pct: { value: r2(yld * 100 * (0.8 + rand() * 0.4)), unit: "%" },
    payout_ratio_pct: { value: epsTtm > 0 ? r2((dps / epsTtm) * 100) : null, unit: "%", formula: "dps_ttm / eps_ttm x 100" },
    ex_div_date: { value: null, text: isoDate(exDiv.getTime() / 1000), unit: null },
    div_date: { value: null, text: isoDate(payDay.getTime() / 1000), unit: null },
    beta: { value: r2(0.6 + rand() * 1.4), unit: null, formula: "cov(r, r_m) / var(r_m), 2Y weekly returns vs a demo market index" },
    short_pct_float: byok,
    short_ratio_days: byok,
  };
  const rows: Record<string, string | number | null>[] = [];
  for (const field of Object.keys(spec)) {
    const s = spec[field];
    if (s === undefined) continue;
    const isByok = s === byok;
    rows.push({
      figi,
      field,
      value: s.value,
      text: s.text ?? null,
      unit: s.unit,
      source: isByok ? BYOK_FUNDAMENTALS_SOURCE : DEMO_SOURCE,
      known_at_utc: isByok ? null : DEMO_FACTS_KNOWN_AT,
      formula: s.formula ?? null,
    });
  }
  return rows;
}

function lastDayOfMonth(year: number, month1: number): number {
  return Date.UTC(year, month1, 0) / 1000;
}

/** `est.eps` rows: the current fiscal quarter and the current and next fiscal years. */
export function demoEpsRows(figi: string, opts: DemoDatasetOptions = {}): Record<string, string | number | null>[] {
  const sec = demoSecurityFor(figi, opts.symbol);
  const rand = mulberry32(seedFor(DATASET_EPS, figi));
  const ccy = majorCurrency(sec.currency);
  const price = sec.basePrice * (ccy === sec.currency ? 1 : 0.01);
  const m = sec.fiscalYearEndMonth;
  const now = DEMO_SESSION_S;
  const demoYear = new Date(now * 1000).getUTCFullYear();
  // Current fiscal year: the first FY end (last day of month m) on or after the demo date.
  let fy = demoYear;
  if (lastDayOfMonth(fy, m) < now) fy++;
  // Current fiscal quarter: the first quarter end on or after the demo date.
  let q = 1;
  let qEndS = 0;
  for (q = 1; q <= 4; q++) {
    const monthsBack = (4 - q) * 3;
    const total = fy * 12 + (m - 1) - monthsBack;
    qEndS = lastDayOfMonth(Math.floor(total / 12), (total % 12) + 1);
    if (qEndS >= now) break;
  }
  const annual = price / (16 + rand() * 30);
  const r2 = (x: number): number => Math.round(x * 100) / 100;
  const plus = (s: number, days: number): string => isoDate(s + days * DAY_S);
  const fy1End = lastDayOfMonth(fy, m);
  const fy2End = lastDayOfMonth(fy + 1, m);
  const rows = [
    { period: `${fy}Q${q}`, end: qEndS, report: plus(qEndS, 28), eps: r2((annual / 4) * (0.95 + rand() * 0.1)), n: 12 + Math.floor(rand() * 30) },
    { period: `FY${fy}`, end: fy1End, report: plus(fy1End, 42), eps: r2(annual), n: 15 + Math.floor(rand() * 30) },
    { period: `FY${fy + 1}`, end: fy2End, report: null, eps: r2(annual * (1.08 + rand() * 0.15)), n: 10 + Math.floor(rand() * 25) },
  ];
  if (!asOfAllows(DEMO_FACTS_KNOWN_AT, opts.asOfUtc)) return [];
  return rows.map((r) => ({
    figi,
    period: r.period,
    period_end: isoDate(r.end),
    report_date: r.report,
    eps_mean: r.eps,
    currency: ccy,
    analysts: r.n,
    source: DEMO_SOURCE,
    known_at_utc: DEMO_FACTS_KNOWN_AT,
  }));
}

const FIRMS = ["Firm A", "Firm B", "Firm C", "Firm D", "Firm E", "Firm F"] as const;
const RATINGS = ["Buy", "Outperform", "Overweight", "Hold", "Neutral", "Underweight", "Buy", "Outperform"] as const;

/** `est.ratings` rows (9 per FIGI, most recent first): synthetic firms and analysts only. */
export function demoRatingRows(figi: string, opts: DemoDatasetOptions = {}): Record<string, string | number | null>[] {
  const sec = demoSecurityFor(figi, opts.symbol);
  const rand = mulberry32(seedFor(DATASET_RATINGS, figi));
  const count = 9;
  const rows: Record<string, string | number | null>[] = [];
  let ts = DEMO_INSTANT_MS - DAY_MS * 3 - 3_600_000 * 4;
  for (let i = 0; i < count; i++) {
    const firm = FIRMS[i % FIRMS.length] ?? "Firm A";
    const rating = RATINGS[Math.floor(rand() * RATINGS.length)] ?? "Hold";
    const targetNew = roundToTick(sec.basePrice * (0.85 + rand() * 0.5), sec.tick >= 1 ? sec.tick : 1);
    const initiation = i === count - 1;
    const targetPrev = initiation ? null : roundToTick(targetNew * (0.85 + rand() * 0.25), sec.tick >= 1 ? sec.tick : 1);
    // Round to whole minutes so the table's MM/DD/YY HH:MM is exact.
    const at = Math.floor(ts / 60_000) * 60_000;
    rows.push({
      figi,
      firm,
      analyst: i === 4 ? null : `Analyst ${i + 1}`,
      rating,
      target_prev: targetPrev,
      target_new: targetNew,
      currency: sec.currency,
      action_ts_utc: new Date(at).toISOString().replace(".000Z", "Z"),
      source: DEMO_SOURCE,
    });
    ts -= DAY_MS * (3 + Math.floor(rand() * 18)) + Math.floor(rand() * 8) * 3_600_000;
  }
  return rows.filter((r) => asOfAllows(String(r.action_ts_utc), opts.asOfUtc));
}

/** One `mkt.session_ref` row for a FIGI, consistent with `demoDaily` (Raw). */
export function demoSessionRefRow(figi: string, symbol?: string): Record<string, string | number | null> {
  const { bars } = dailySeries(figi, symbol);
  const L = bars.length - 1;
  const at = (arr: Float64Array, i: number): number | null => {
    const v = i >= 0 ? arr[i] : undefined;
    return v === undefined || Number.isNaN(v) ? null : v;
  };
  const t = bars.time[L] ?? DEMO_SESSION_S;
  const yearStart = Date.UTC(new Date(t * 1000).getUTCFullYear(), 0, 1) / 1000;
  let ytd = L;
  while (ytd > 0 && (bars.time[ytd] ?? 0) >= yearStart) ytd--;
  let hi = Number.NEGATIVE_INFINITY;
  let lo = Number.POSITIVE_INFINITY;
  for (let i = L; i >= 0 && (bars.time[i] ?? 0) > t - 365 * DAY_S; i--) {
    hi = Math.max(hi, bars.high[i] ?? Number.NEGATIVE_INFINITY);
    lo = Math.min(lo, bars.low[i] ?? Number.POSITIVE_INFINITY);
  }
  let vsum = 0;
  let vn = 0;
  for (let i = L - 10; i < L; i++) {
    const v = at(bars.volume, i);
    if (v !== null) {
      vsum += v;
      vn++;
    }
  }
  return {
    instrument: figi,
    session_date: isoDate(t),
    prev_close: at(bars.close, L - 1),
    open: at(bars.open, L),
    ytd_base: at(bars.close, ytd),
    hi_52w: Number.isFinite(hi) ? hi : null,
    lo_52w: Number.isFinite(lo) ? lo : null,
    avg_vol_10d: vn === 0 ? null : Math.round(vsum / vn),
    close_5d: at(bars.close, L - 5),
    close_1m: at(bars.close, L - 21),
  };
}

/** Twelve upper-case letters or digits: the shape of the shell's mock-path placeholder FIGIs, which the
 *  canonical check rejects (they may hold vowels). Demo fixtures only; nothing is validated with it. */
const DEMO_FIGI_LIKE_RE = /^[A-Z0-9]{12}$/;

/** FIGIs of a `mkt.session_ref` key: FIGIs (canonical, or the shell's mock placeholders) from a `,`-joined
 *  list; a universe id yields none. */
export function figisOfKey(key: string): string[] {
  return key
    .split(",")
    .map((s) => s.trim())
    .filter((s) => FIGI_RE.test(s) || DEMO_FIGI_LIKE_RE.test(s));
}

export const CORE_DEMO_DATASETS: readonly CoreDatasetId[] = [DATASET_PROFILE, DATASET_SNAPSHOT, DATASET_EPS, DATASET_RATINGS, DATASET_SESSION_REF];

export function isCoreDemoDataset(dataset: string): dataset is CoreDatasetId {
  return (CORE_DEMO_DATASETS as readonly string[]).includes(dataset);
}

/**
 * The Arrow fixture for a core dataset (exact §4.8.4 schema), or null for an unknown id.
 * `params.symbol` (optional) picks the demo profile when the FIGI is not in the directory.
 */
export function demoDataset(dataset: string, key: string, params: Readonly<Record<string, string>> = {}, asOfUtc?: string): ArrayBuffer | null {
  if (!isCoreDemoDataset(dataset)) return null;
  const symbol = params.symbol;
  const opts: DemoDatasetOptions = { ...(symbol === undefined ? {} : { symbol }), ...(asOfUtc === undefined ? {} : { asOfUtc }) };
  const schema = DATASET_SCHEMAS[dataset];
  switch (dataset) {
    case DATASET_PROFILE:
      return encodeRows(schema, asOfAllows(DEMO_FACTS_KNOWN_AT, asOfUtc) ? [demoProfileRow(key, opts)] : []);
    case DATASET_SNAPSHOT:
      return encodeRows(schema, asOfAllows(DEMO_FACTS_KNOWN_AT, asOfUtc) ? demoSnapshotRows(key, opts) : []);
    case DATASET_EPS:
      return encodeRows(schema, demoEpsRows(key, opts));
    case DATASET_RATINGS:
      return encodeRows(schema, demoRatingRows(key, opts));
    case DATASET_SESSION_REF:
    {
      // `params.symbol` names the security of a single-FIGI key (DES, G); lists use the directory.
      const figis = figisOfKey(key);
      return encodeRows(schema, figis.map((f) => demoSessionRefRow(f, figis.length === 1 ? symbol : undefined)));
    }
  }
}
