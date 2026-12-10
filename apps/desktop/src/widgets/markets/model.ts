// Markets batch D (SPEC-0021 A6): pure models of HP, BETA, GC and WIRP. No DOM, no IPC.
// Nulls stay nulls: a missing value is `null`, never 0 (honesty rule).
import { tableFromIPC } from "apache-arrow";
import type { Bars } from "../core/chart/core/types";

// ------------------------------------------------------------------------------------------------ HP

/** One `HP` row: a stored daily bar and its change against the session before it. */
export interface HpRow {
  /** Bar date (UTC midnight, epoch seconds). */
  readonly time: number;
  readonly open: number | null;
  readonly high: number | null;
  readonly low: number | null;
  readonly close: number | null;
  readonly volume: number | null;
  /** Close-to-close change, percent (null for the oldest row or a missing close). */
  readonly chgPct: number | null;
  readonly chg: number | null;
}

const num = (v: number | undefined): number | null => (v !== undefined && Number.isFinite(v) ? v : null);

/** HP rows, newest first. */
export function hpRows(bars: Bars): HpRow[] {
  const out: HpRow[] = [];
  let prev: number | null = null;
  for (let i = 0; i < bars.length; i++) {
    const close = num(bars.close[i]);
    const chg = close !== null && prev !== null ? close - prev : null;
    const chgPct = chg !== null && prev !== null && prev !== 0 ? (chg / prev) * 100 : null;
    out.push({
      time: bars.time[i] ?? Number.NaN,
      open: num(bars.open[i]),
      high: num(bars.high[i]),
      low: num(bars.low[i]),
      close,
      volume: num(bars.volume[i]),
      chg,
      chgPct,
    });
    if (close !== null) prev = close;
  }
  return out.reverse();
}

// ---------------------------------------------------------------------------------------------- BETA

export type BetaWindow = "6M" | "1Y" | "2Y" | "5Y";
export const BETA_WINDOWS: readonly BetaWindow[] = ["6M", "1Y", "2Y", "5Y"];
const WINDOW_DAYS: Record<BetaWindow, number> = { "6M": 182, "1Y": 365, "2Y": 730, "5Y": 1826 };
/** Fewer common returns than this: no regression is shown (too few to mean anything). */
export const MIN_OBSERVATIONS = 20;

export interface BetaResult {
  readonly beta: number;
  readonly alpha: number;
  readonly r2: number;
  readonly correlation: number;
  /** Common return observations used. */
  readonly n: number;
  /** First and last return dates (epoch seconds). */
  readonly from: number;
  readonly to: number;
  /** Paired returns (percent) for the scatter: `[benchmark, security]`. */
  readonly points: readonly (readonly [number, number])[];
}

/** Simple daily returns keyed by UTC day (listings stamp their sessions at different hours), for bars in `[fromSec, ∞)`. */
function returnsByDay(bars: Bars, fromSec: number): Map<number, number> {
  const out = new Map<number, number>();
  let prev: number | null = null;
  for (let i = 0; i < bars.length; i++) {
    const c = num(bars.close[i]);
    const t = bars.time[i] ?? Number.NaN;
    if (c === null) continue;
    if (prev !== null && prev !== 0 && t >= fromSec) out.set(Math.floor(t / 86_400), c / prev - 1);
    prev = c;
  }
  return out;
}

/**
 * OLS of the security's simple daily returns on the benchmark's, on their common dates within the
 * `window` ending at the last common date. Null below {@link MIN_OBSERVATIONS} observations or with a
 * flat benchmark.
 */
export function regressBeta(security: Bars, benchmark: Bars, window: BetaWindow): BetaResult | null {
  const lastSec = Math.min(security.time[security.length - 1] ?? Number.NaN, benchmark.time[benchmark.length - 1] ?? Number.NaN);
  if (!Number.isFinite(lastSec)) return null;
  const fromSec = lastSec - WINDOW_DAYS[window] * 86_400;
  const ys = returnsByDay(security, fromSec);
  const xs = returnsByDay(benchmark, fromSec);
  const lastDay = Math.floor(lastSec / 86_400);
  const pairs: [number, number, number][] = [];
  for (const [day, x] of xs) {
    const y = ys.get(day);
    if (y !== undefined && day <= lastDay) pairs.push([day * 86_400, x, y]);
  }
  pairs.sort((a, b) => a[0] - b[0]);
  const n = pairs.length;
  if (n < MIN_OBSERVATIONS) return null;
  let mx = 0;
  let my = 0;
  for (const [, x, y] of pairs) {
    mx += x;
    my += y;
  }
  mx /= n;
  my /= n;
  let sxx = 0;
  let sxy = 0;
  let syy = 0;
  for (const [, x, y] of pairs) {
    sxx += (x - mx) ** 2;
    sxy += (x - mx) * (y - my);
    syy += (y - my) ** 2;
  }
  if (sxx <= 0) return null;
  const beta = sxy / sxx;
  const alpha = my - beta * mx;
  const correlation = syy > 0 ? sxy / Math.sqrt(sxx * syy) : 0;
  return {
    beta,
    alpha,
    r2: correlation * correlation,
    correlation,
    n,
    from: pairs[0]?.[0] ?? Number.NaN,
    to: pairs[n - 1]?.[0] ?? Number.NaN,
    points: pairs.map(([, x, y]) => [x * 100, y * 100] as const),
  };
}

/** The default benchmark of a listing: BOVA11 for B3, SPY for US listings. */
export function defaultBenchmark(exchange: string | null): { symbol: string; exchange: string } {
  // Resolved listings read as the MIC (PETR4 BVMF); typed ones as B3.
  const br = exchange !== null && ["B3", "BVMF", "BOVESPA"].includes(exchange.toUpperCase());
  return br ? { symbol: "BOVA11", exchange: "B3" } : { symbol: "SPY", exchange: "US" };
}

// ------------------------------------------------------------------------------------------ GC, WIRP

export const DATASET_RATES = "rates.curves";
export type RatesKey = "GC.US" | "GC.BR" | "WIRP.US" | "WIRP.BR";

/** Step grids of the WIRP.BR probabilities (SPEC-0030 H7), bp. */
export const STEP_GRIDS = [25, 50] as const;
export type StepGrid = (typeof STEP_GRIDS)[number];

/** Two-point step probabilities on one grid: lower point (bp) and P(lower), P(lower + grid). */
export interface StepProbs {
  readonly loBp: number;
  readonly pLo: number;
  readonly pHi: number;
}

export interface RatePoint {
  readonly label: string;
  readonly years: number;
  readonly value: number | null;
  readonly date: string | null;
  readonly changeBp: number | null;
  /** WIRP.BR path: implied move against the previous meeting, bp. */
  readonly moveBp: number | null;
  /** WIRP PREM: implied target − Focus median, bp. */
  readonly premBp: number | null;
  /** Host code: why `value` is missing (or `IMPLAUSIBLE_MOVE`). */
  readonly note: string | null;
  /** Host code: why `premBp` is missing. */
  readonly premNote: string | null;
  readonly steps: Readonly<Record<StepGrid, StepProbs | null>>;
}

export interface RateCurve {
  readonly id: string;
  readonly label: string;
  readonly date: string | null;
  readonly state: string;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly knownAtMs: number | null;
  readonly points: readonly RatePoint[];
  /** WIRP.BR path: model hypotheses (`H1: …`). */
  readonly hypotheses: readonly string[];
  /** WIRP.BR path: CDI − Selic target spread used, bp. */
  readonly spreadBp: number | null;
}

export interface Rates {
  readonly key: string;
  readonly refreshing: boolean;
  readonly policyRate: number | null;
  readonly policyLabel: string | null;
  readonly policySource: string | null;
  readonly curves: readonly RateCurve[];
  /** The stream carries the personal-use label (D5). */
  readonly personalUse: boolean;
}

type Json = Record<string, unknown>;
const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);
const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

function cell(v: unknown): number | null {
  if (typeof v === "number") return Number.isFinite(v) ? v : null;
  if (typeof v === "bigint") return Number(v);
  return null;
}

/** Decodes `rates.curves`: per-curve state from `sentinel.status`, points from the rows. */
export function decodeRates(buffer: ArrayBuffer): Rates {
  const empty: Rates = { key: "", refreshing: false, policyRate: null, policyLabel: null, policySource: null, curves: [], personalUse: false };
  if (buffer.byteLength === 0) return empty;
  const table = tableFromIPC(new Uint8Array(buffer));
  let status: Json = {};
  try {
    const raw = table.schema.metadata.get("sentinel.status");
    const v: unknown = raw === undefined ? {} : JSON.parse(raw);
    if (typeof v === "object" && v !== null) status = v as Json;
  } catch {
    status = {};
  }
  const byCurve = new Map<string, RatePoint[]>();
  const col = (n: string) => table.getChild(n);
  const ids = col("curve_id");
  for (let i = 0; i < table.numRows; i++) {
    const id = jStr(ids?.get(i));
    const label = jStr(col("label")?.get(i));
    const years = cell(col("years")?.get(i));
    if (id === null || label === null || years === null) continue;
    const list = byCurve.get(id) ?? [];
    const steps = {} as Record<StepGrid, StepProbs | null>;
    for (const g of STEP_GRIDS) {
      const lo = cell(col(`step${g}_lo_bp`)?.get(i));
      const pLo = cell(col(`step${g}_p_lo`)?.get(i));
      const pHi = cell(col(`step${g}_p_hi`)?.get(i));
      steps[g] = lo !== null && pLo !== null && pHi !== null ? { loBp: lo, pLo, pHi } : null;
    }
    list.push({
      label,
      years,
      value: cell(col("value")?.get(i)),
      date: jStr(col("date")?.get(i)),
      changeBp: cell(col("change_bp")?.get(i)),
      moveBp: cell(col("move_bp")?.get(i)),
      premBp: cell(col("prem_bp")?.get(i)),
      note: jStr(col("note")?.get(i)),
      premNote: jStr(col("prem_note")?.get(i)),
      steps,
    });
    byCurve.set(id, list);
  }
  const curvesJson = Array.isArray(status["curves"]) ? (status["curves"] as unknown[]) : [];
  const curves: RateCurve[] = [];
  for (const c of curvesJson) {
    if (typeof c !== "object" || c === null) continue;
    const j = c as Json;
    const id = jStr(j["id"]);
    if (id === null) continue;
    const known = jStr(j["known_at"]);
    const knownMs = known === null ? Number.NaN : Date.parse(known);
    curves.push({
      id,
      label: jStr(j["label"]) ?? id,
      date: jStr(j["date"]),
      state: jStr(j["state"]) ?? "unavailable",
      reason: jStr(j["reason"]),
      source: jStr(j["source"]),
      personalUse: j["personal_use"] === true,
      knownAtMs: Number.isFinite(knownMs) ? knownMs : null,
      points: byCurve.get(id) ?? [],
      hypotheses: Array.isArray(j["hypotheses"]) ? (j["hypotheses"] as unknown[]).filter((x): x is string => typeof x === "string") : [],
      spreadBp: jNum(j["spread_bp"]),
    });
  }
  return {
    key: jStr(status["key"]) ?? "",
    refreshing: status["refreshing"] === true,
    policyRate: jNum(status["policy_rate"]),
    policyLabel: jStr(status["policy_label"]),
    policySource: jStr(status["policy_source"]),
    curves,
    personalUse: table.schema.metadata.get("sentinel.use_class") === "personal_use",
  };
}

/** One GC table row: a tenor with the latest yield and its value on each compare curve. */
export interface CurveRow {
  readonly label: string;
  readonly years: number;
  readonly latest: number | null;
  /** By compare curve id (`1W`, `1M`, `1Y`, …): `[value, change in bp vs latest]`. */
  readonly compares: Readonly<Record<string, { value: number | null; changeBp: number | null }>>;
}

/** GC rows: the `latest` curve's tenors, each with the compare curves' values and bp changes. */
export function curveRows(rates: Rates): CurveRow[] {
  const latest = rates.curves.find((c) => c.id === "latest");
  if (latest === undefined) return [];
  const others = rates.curves.filter((c) => c.id !== "latest");
  return [...latest.points]
    .sort((a, b) => a.years - b.years)
    .map((p) => {
      const compares: Record<string, { value: number | null; changeBp: number | null }> = {};
      for (const c of others) {
        const q = c.points.find((x) => x.label === p.label) ?? null;
        const value = q?.value ?? null;
        const changeBp = value !== null && p.value !== null ? Math.round((p.value - value) * 10_000) / 100 : null;
        compares[c.id] = { value, changeBp };
      }
      return { label: p.label, years: p.years, latest: p.value, compares };
    });
}

/** One WIRP row: a policy meeting with the market-implied rate and (BR) the survey median. */
export interface WirpRow {
  readonly meeting: string;
  readonly date: string | null;
  readonly implied: number | null;
  readonly impliedBp: number | null;
  /** Implied move at this meeting (WIRP.BR path), bp. */
  readonly moveBp: number | null;
  readonly steps: Readonly<Record<StepGrid, StepProbs | null>>;
  /** Why the implied value is missing, or `IMPLAUSIBLE_MOVE`. */
  readonly note: string | null;
  readonly survey: number | null;
  readonly surveyBp: number | null;
  /** WIRP PREM, bp, and why it is missing. */
  readonly premBp: number | null;
  readonly premNote: string | null;
}

/** WIRP rows by meeting: `market` curve points joined with `survey` points on the meeting label. */
export function wirpRows(rates: Rates): WirpRow[] {
  const market = rates.curves.find((c) => c.id === "market")?.points ?? [];
  const survey = rates.curves.find((c) => c.id === "survey")?.points ?? [];
  const labels: { label: string; years: number; date: string | null }[] = [];
  for (const p of [...market, ...survey]) {
    if (!labels.some((l) => l.label === p.label)) labels.push({ label: p.label, years: p.years, date: p.date });
  }
  labels.sort((a, b) => a.years - b.years);
  return labels.map((l) => {
    const m = market.find((p) => p.label === l.label);
    const s = survey.find((p) => p.label === l.label);
    return {
      meeting: l.label,
      date: m?.date ?? s?.date ?? l.date,
      implied: m?.value ?? null,
      impliedBp: m?.changeBp ?? null,
      moveBp: m?.moveBp ?? null,
      steps: m?.steps ?? { 25: null, 50: null },
      note: m?.note ?? null,
      survey: s?.value ?? null,
      surveyBp: s?.changeBp ?? null,
      premBp: m?.premBp ?? null,
      premNote: m?.premNote ?? null,
    };
  });
}

/**
 * Two-point step probabilities as text: `−25 bp 100%`, or `−50 40% · −25 60%` (lower point first).
 * Null without probabilities.
 */
export function stepText(p: StepProbs | null, grid: StepGrid): string | null {
  if (p === null) return null;
  const pt = (bp: number): string => (Math.round(bp) === 0 ? "0" : `${bp > 0 ? "+" : "−"}${Math.abs(Math.round(bp))}`);
  const pc = (x: number): string => `${Math.round(x * 100)}%`;
  const hi = p.loBp + grid;
  if (p.pHi <= 0) return `${pt(p.loBp)} ${pc(1)}`;
  if (p.pLo <= 0) return `${pt(hi)} ${pc(1)}`;
  return `${pt(p.loBp)} ${pc(p.pLo)} · ${pt(hi)} ${pc(p.pHi)}`;
}

/** A host reason code as plain words. */
export function reasonWords(reason: string | null): string {
  switch (reason) {
    case "NO_SOURCE":
    case "OPT_IN_REQUIRED":
      return "needs personal-use sources (Settings)";
    case "MISSING_CREDENTIAL":
      return "needs your FRED key (KEYS)";
    case "NOT_KNOWN_AS_OF":
      return "not known at this time";
    case "SPREAD_UNAVAILABLE":
      return "need the CDI − Selic spread (SGS 4389 / 432), not available yet";
    case "NO_VERTEX_AFTER_MEETING":
      return "no DI1 contract after this meeting";
    case "MULTIPLE_MEETINGS_BETWEEN_VERTICES":
      return "two meetings between DI1 contracts";
    case "IMPLAUSIBLE_MOVE":
      return "implausible move (over 300 bp)";
    case null:
      return "not available";
    default:
      return reason.toLowerCase().replace(/_/g, " ");
  }
}
