// C1 datasets of the equities pack (equities batch C): `eq.analyst` (ANR), `eq.estimates` (EE/EEG),
// `eq.earnings` (ERN), `eq.dividends` (DVD), `eq.holders` (HDS), `eq.short` (SI) and `eq.screen` (EQS),
// served by the host (`equity.summary` / `equity.screen`). A dataset with several row shapes carries a
// `kind` column; the answer's state rides the schema metadata `sentinel.status` (JSON). Pure: no DOM.
// Nulls stay null: a missing number is never 0.
import type { DataHubClient } from "../../registry/contracts";
import { decodeTable, type Row } from "../monitors/data/arrow";

export const DATASET_ANALYST = "eq.analyst";
export const DATASET_ESTIMATES = "eq.estimates";
export const DATASET_EARNINGS = "eq.earnings";
export const DATASET_DIVIDENDS = "eq.dividends";
export const DATASET_HOLDERS = "eq.holders";
export const DATASET_SHORT = "eq.short";
export const DATASET_SCREEN = "eq.screen";
export const STATUS_KEY = "sentinel.status";

export type SourceState = "live" | "eod" | "pending" | "unavailable";

/** Where an answer came from, and why it may be empty. */
export interface EqStatus {
  readonly state: SourceState;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  /** Capture time, epoch ms. */
  readonly knownAtMs: number | null;
  readonly refreshing: boolean;
  readonly symbol: string | null;
  readonly name: string | null;
  readonly currency: string | null;
  readonly financialCurrency: string | null;
  /** EQS only. */
  readonly total: number | null;
  readonly sectors: readonly string[];
}

type Json = Record<string, unknown>;
const STATES: ReadonlySet<string> = new Set(["live", "eod", "pending", "unavailable"]);
const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);
const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

export function decodeStatus(metadata: ReadonlyMap<string, string>): EqStatus {
  let j: Json = {};
  const raw = metadata.get(STATUS_KEY);
  if (raw !== undefined) {
    try {
      const v: unknown = JSON.parse(raw);
      if (typeof v === "object" && v !== null) j = v as Json;
    } catch {
      j = {};
    }
  }
  const state = jStr(j["state"]);
  const known = jStr(j["known_at"]);
  const knownMs = known === null ? NaN : Date.parse(known);
  const sectors = Array.isArray(j["sectors"]) ? (j["sectors"] as unknown[]).filter((s): s is string => typeof s === "string") : [];
  return {
    state: state !== null && STATES.has(state) ? (state as SourceState) : "unavailable",
    reason: jStr(j["reason"]),
    source: jStr(j["source"]),
    personalUse: j["personal_use"] === true,
    knownAtMs: Number.isFinite(knownMs) ? knownMs : null,
    refreshing: j["refreshing"] === true,
    symbol: jStr(j["symbol"]),
    name: jStr(j["name"]),
    currency: jStr(j["currency"]),
    financialCurrency: jStr(j["financial_currency"]),
    total: jNum(j["total"]),
    sectors,
  };
}

/** The host is still fetching (ask again shortly). */
export function unsettled(s: EqStatus): boolean {
  return s.refreshing || s.state === "pending";
}

const str = (v: Row[string] | undefined): string | null => (typeof v === "string" ? v : null);
const num = (v: Row[string] | undefined): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

// ---- listing ---------------------------------------------------------------------------------------------

export interface Listing {
  readonly ticker: string;
  readonly exchange: string;
}

const TICKER = /^[A-Za-z0-9_-]{1,32}$/;
const EXCHANGE = /^[A-Z0-9]{2,8}$/;
const B3_SHAPE = /^[A-Z]{4}\d{1,2}[A-Z]?$/;

/** `PETR4 B3` → PETR4 / B3; `AAPL US` → AAPL / US; a bare ticker is B3 when it has the B3 shape, else US. */
export function listingOf(symbolDisplay: string | undefined): Listing | null {
  const parts = (symbolDisplay ?? "").trim().split(/\s+/);
  const ticker = (parts[0] ?? "").toUpperCase().replace(/[./]/g, "-");
  if (!TICKER.test(ticker)) return null;
  const second = parts[1]?.toUpperCase();
  if (second !== undefined && EXCHANGE.test(second)) return { ticker, exchange: second };
  return { ticker, exchange: B3_SHAPE.test(ticker) ? "B3" : "US" };
}

/** `true` for a Brazilian listing (B3 exchange tokens). */
export function isB3(listing: Listing): boolean {
  return ["B3", "BVMF", "BZ", "SA"].includes(listing.exchange);
}

export function querySection(hub: DataHubClient, dataset: string, figi: string, listing: Listing, nowMs: number): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({
    kind: "dataset",
    dataset,
    key: figi,
    params: { ticker: listing.ticker, exchange: listing.exchange },
    asOfUtc: new Date(nowMs).toISOString(),
  });
}

// ---- ANR -------------------------------------------------------------------------------------------------

export interface RecTrend {
  readonly period: string;
  readonly strongBuy: number;
  readonly buy: number;
  readonly hold: number;
  readonly sell: number;
  readonly strongSell: number;
}

export interface RatingAction {
  readonly date: string;
  readonly firm: string;
  readonly toGrade: string | null;
  readonly fromGrade: string | null;
  readonly action: string | null;
  readonly priceTarget: number | null;
  readonly priorPriceTarget: number | null;
}

export interface Analyst {
  readonly price: number | null;
  readonly targetMean: number | null;
  readonly targetMedian: number | null;
  readonly targetHigh: number | null;
  readonly targetLow: number | null;
  readonly analysts: number | null;
  readonly recKey: string | null;
  readonly recMean: number | null;
  readonly trend: readonly RecTrend[];
  readonly actions: readonly RatingAction[];
}

export function decodeAnalyst(buffer: ArrayBuffer): { status: EqStatus; analyst: Analyst | null } {
  const { rows, metadata } = decodeTable(buffer);
  const status = decodeStatus(metadata);
  const target = rows.find((r) => r["kind"] === "target");
  if (target === undefined) return { status, analyst: null };
  const n = (v: Row[string] | undefined): number => num(v) ?? 0;
  return {
    status,
    analyst: {
      price: num(target["price"]),
      targetMean: num(target["target_mean"]),
      targetMedian: num(target["target_median"]),
      targetHigh: num(target["target_high"]),
      targetLow: num(target["target_low"]),
      analysts: num(target["analysts"]),
      recKey: str(target["rec_key"]),
      recMean: num(target["rec_mean"]),
      trend: rows
        .filter((r) => r["kind"] === "trend")
        .map((r) => ({ period: str(r["period"]) ?? "", strongBuy: n(r["strong_buy"]), buy: n(r["buy"]), hold: n(r["hold"]), sell: n(r["sell"]), strongSell: n(r["strong_sell"]) })),
      actions: rows
        .filter((r) => r["kind"] === "action")
        .map((r) => ({
          date: str(r["date"]) ?? "",
          firm: str(r["firm"]) ?? "",
          toGrade: str(r["to_grade"]),
          fromGrade: str(r["from_grade"]),
          action: str(r["action"]),
          priceTarget: num(r["price_target"]),
          priorPriceTarget: num(r["prior_price_target"]),
        })),
    },
  };
}

// ---- EE / EEG --------------------------------------------------------------------------------------------

export interface Estimate {
  readonly period: string;
  readonly endDate: string | null;
  readonly growth: number | null;
  readonly epsAvg: number | null;
  readonly epsLow: number | null;
  readonly epsHigh: number | null;
  readonly epsYearAgo: number | null;
  readonly epsAnalysts: number | null;
  readonly epsGrowth: number | null;
  readonly revAvg: number | null;
  readonly revLow: number | null;
  readonly revHigh: number | null;
  readonly revYearAgo: number | null;
  readonly revAnalysts: number | null;
  readonly revGrowth: number | null;
  /** EPS consensus 90, 60, 30 and 7 days ago and now (oldest first; null = not recorded). */
  readonly epsTrend: readonly (number | null)[];
  readonly up7d: number | null;
  readonly up30d: number | null;
  readonly down7d: number | null;
  readonly down30d: number | null;
}

export function decodeEstimates(buffer: ArrayBuffer): { status: EqStatus; estimates: Estimate[] } {
  const { rows, metadata } = decodeTable(buffer);
  return {
    status: decodeStatus(metadata),
    estimates: rows.map((r) => ({
      period: str(r["period"]) ?? "",
      endDate: str(r["end_date"]),
      growth: num(r["growth"]),
      epsAvg: num(r["eps_avg"]),
      epsLow: num(r["eps_low"]),
      epsHigh: num(r["eps_high"]),
      epsYearAgo: num(r["eps_year_ago"]),
      epsAnalysts: num(r["eps_analysts"]),
      epsGrowth: num(r["eps_growth"]),
      revAvg: num(r["rev_avg"]),
      revLow: num(r["rev_low"]),
      revHigh: num(r["rev_high"]),
      revYearAgo: num(r["rev_year_ago"]),
      revAnalysts: num(r["rev_analysts"]),
      revGrowth: num(r["rev_growth"]),
      epsTrend: [num(r["eps_trend_90d"]), num(r["eps_trend_60d"]), num(r["eps_trend_30d"]), num(r["eps_trend_7d"]), num(r["eps_trend_current"])],
      up7d: num(r["up_7d"]),
      up30d: num(r["up_30d"]),
      down7d: num(r["down_7d"]),
      down30d: num(r["down_30d"]),
    })),
  };
}

// ---- ERN -------------------------------------------------------------------------------------------------

export interface EarningsReport {
  readonly quarterEnd: string;
  readonly epsActual: number | null;
  readonly epsEstimate: number | null;
  readonly epsDifference: number | null;
  /** Fraction. */
  readonly surprisePct: number | null;
}

export interface EarningsPeriod {
  readonly label: string;
  readonly freq: "quarterly" | "yearly";
  readonly revenue: number | null;
  readonly earnings: number | null;
}

export interface NextEarnings {
  readonly date: string | null;
  readonly dateEnd: string | null;
  readonly estimated: boolean;
  readonly epsAvg: number | null;
  readonly epsLow: number | null;
  readonly epsHigh: number | null;
  readonly revAvg: number | null;
  readonly revLow: number | null;
  readonly revHigh: number | null;
}

export interface Earnings {
  readonly next: NextEarnings | null;
  readonly history: readonly EarningsReport[];
  readonly periods: readonly EarningsPeriod[];
}

export function decodeEarnings(buffer: ArrayBuffer): { status: EqStatus; earnings: Earnings } {
  const { rows, metadata } = decodeTable(buffer);
  const next = rows.find((r) => r["kind"] === "next");
  return {
    status: decodeStatus(metadata),
    earnings: {
      next:
        next === undefined
          ? null
          : {
              date: str(next["date"]),
              dateEnd: str(next["date_end"]),
              estimated: next["estimated"] === true,
              epsAvg: num(next["eps_avg"]),
              epsLow: num(next["eps_low"]),
              epsHigh: num(next["eps_high"]),
              revAvg: num(next["rev_avg"]),
              revLow: num(next["rev_low"]),
              revHigh: num(next["rev_high"]),
            },
      history: rows
        .filter((r) => r["kind"] === "report")
        .map((r) => ({
          quarterEnd: str(r["quarter_end"]) ?? "",
          epsActual: num(r["eps_actual"]),
          epsEstimate: num(r["eps_estimate"]),
          epsDifference: num(r["eps_difference"]),
          surprisePct: num(r["surprise_pct"]),
        })),
      periods: rows
        .filter((r) => r["kind"] === "period")
        .map((r) => ({ label: str(r["label"]) ?? "", freq: r["freq"] === "yearly" ? "yearly" : "quarterly", revenue: num(r["revenue"]), earnings: num(r["earnings"]) })),
    },
  };
}

// ---- DVD -------------------------------------------------------------------------------------------------

export interface Dividend {
  readonly exDate: string;
  readonly amount: number;
}

export interface Dividends {
  readonly price: number | null;
  readonly rateFwd: number | null;
  /** Fraction. */
  readonly yieldFwd: number | null;
  readonly rateTtm: number | null;
  /** Fraction. */
  readonly yieldTtm: number | null;
  /** Fraction. */
  readonly payoutRatio: number | null;
  /** Percent. */
  readonly yield5yAvgPct: number | null;
  readonly nextExDate: string | null;
  readonly nextPayDate: string | null;
  /** Oldest first. */
  readonly history: readonly Dividend[];
}

export function decodeDividends(buffer: ArrayBuffer): { status: EqStatus; dividends: Dividends | null } {
  const { rows, metadata } = decodeTable(buffer);
  const status = decodeStatus(metadata);
  const s = rows.find((r) => r["kind"] === "summary");
  if (s === undefined) return { status, dividends: null };
  const history: Dividend[] = [];
  for (const r of rows) {
    const exDate = str(r["ex_date"]);
    const amount = num(r["amount"]);
    if (r["kind"] === "dividend" && exDate !== null && amount !== null) history.push({ exDate, amount });
  }
  return {
    status,
    dividends: {
      price: num(s["price"]),
      rateFwd: num(s["rate_fwd"]),
      yieldFwd: num(s["yield_fwd"]),
      rateTtm: num(s["rate_ttm"]),
      yieldTtm: num(s["yield_ttm"]),
      payoutRatio: num(s["payout_ratio"]),
      yield5yAvgPct: num(s["yield_5y_avg_pct"]),
      nextExDate: str(s["next_ex_date"]),
      nextPayDate: str(s["next_pay_date"]),
      history,
    },
  };
}

/** Cash dividends per calendar year of the ex-date (oldest first). */
export function annualDividends(history: readonly Dividend[]): { year: string; total: number; count: number }[] {
  const by = new Map<string, { total: number; count: number }>();
  for (const d of history) {
    const y = d.exDate.slice(0, 4);
    const cur = by.get(y) ?? { total: 0, count: 0 };
    by.set(y, { total: cur.total + d.amount, count: cur.count + 1 });
  }
  return [...by.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([year, v]) => ({ year, ...v }));
}

// ---- HDS -------------------------------------------------------------------------------------------------

export type HolderKind = "institution" | "fund" | "insider";

export interface Holder {
  readonly kind: HolderKind;
  readonly name: string;
  readonly pctHeld: number | null;
  readonly position: number | null;
  readonly value: number | null;
  readonly reportDate: string | null;
  readonly pctChange: number | null;
  readonly relation: string | null;
  readonly transaction: string | null;
}

export interface Holders {
  readonly insidersPct: number | null;
  readonly institutionsPct: number | null;
  readonly institutionsFloatPct: number | null;
  readonly institutionsCount: number | null;
  readonly rows: readonly Holder[];
}

export function decodeHolders(buffer: ArrayBuffer): { status: EqStatus; holders: Holders | null } {
  const { rows, metadata } = decodeTable(buffer);
  const status = decodeStatus(metadata);
  const b = rows.find((r) => r["kind"] === "breakdown");
  if (b === undefined) return { status, holders: null };
  const list: Holder[] = [];
  for (const r of rows) {
    const kind = r["kind"];
    const name = str(r["name"]);
    if ((kind !== "institution" && kind !== "fund" && kind !== "insider") || name === null) continue;
    list.push({
      kind,
      name,
      pctHeld: num(r["pct_held"]),
      position: num(r["position"]),
      value: num(r["value"]),
      reportDate: str(r["report_date"]) ?? str(r["date"]),
      pctChange: num(r["pct_change"]),
      relation: str(r["relation"]),
      transaction: str(r["transaction"]),
    });
  }
  return {
    status,
    holders: {
      insidersPct: num(b["insiders_pct"]),
      institutionsPct: num(b["institutions_pct"]),
      institutionsFloatPct: num(b["institutions_float_pct"]),
      institutionsCount: num(b["institutions_count"]),
      rows: list,
    },
  };
}

// ---- SI --------------------------------------------------------------------------------------------------

export interface ShortInterest {
  readonly sharesShort: number | null;
  readonly sharesShortPrior: number | null;
  readonly shortRatio: number | null;
  readonly shortPctFloat: number | null;
  readonly shortPctOut: number | null;
  readonly settlementDate: string | null;
  readonly priorDate: string | null;
  readonly floatShares: number | null;
  readonly sharesOut: number | null;
}

export function decodeShort(buffer: ArrayBuffer): { status: EqStatus; short: ShortInterest | null } {
  const { rows, metadata } = decodeTable(buffer);
  const r = rows[0];
  return {
    status: decodeStatus(metadata),
    short:
      r === undefined
        ? null
        : {
            sharesShort: num(r["shares_short"]),
            sharesShortPrior: num(r["shares_short_prior"]),
            shortRatio: num(r["short_ratio"]),
            shortPctFloat: num(r["short_pct_float"]),
            shortPctOut: num(r["short_pct_out"]),
            settlementDate: str(r["settlement_date"]),
            priorDate: str(r["prior_date"]),
            floatShares: num(r["float_shares"]),
            sharesOut: num(r["shares_out"]),
          },
  };
}

// ---- EQS -------------------------------------------------------------------------------------------------

export interface ScreenRow {
  readonly ticker: string;
  readonly exchange: string;
  readonly vendorSymbol: string;
  readonly name: string | null;
  readonly sector: string | null;
  readonly industry: string | null;
  readonly currency: string | null;
  readonly last: number | null;
  /** Percent. */
  readonly chgPct: number | null;
  readonly volume: number | null;
  readonly mcapUsd: number | null;
  readonly pe: number | null;
  /** Percent. */
  readonly divYieldPct: number | null;
  /** Percent. */
  readonly perfYtdPct: number | null;
}

export interface ScreenFilters {
  readonly market: "US" | "BR";
  readonly sector: string;
  /** US$ billions (UI unit). */
  readonly mcapMinBn: number | null;
  readonly peMin: number | null;
  readonly peMax: number | null;
  /** Percent. */
  readonly divYieldMin: number | null;
  readonly chgMin: number | null;
  readonly chgMax: number | null;
  /** Shares, millions (UI unit). */
  readonly volumeMinM: number | null;
  readonly sort: "mcap" | "chg" | "volume" | "pe" | "div_yield" | "name" | "perf_ytd";
  readonly descending: boolean;
}

export const SCREEN_LIMIT = 300;

/** The `eq.screen` params of a filter set (empty bounds are omitted). */
export function screenParams(f: ScreenFilters): Record<string, string> {
  const out: Record<string, string> = { sort: f.sort, desc: f.descending ? "1" : "0", limit: String(SCREEN_LIMIT) };
  const put = (k: string, v: number | null, scale = 1): void => {
    if (v !== null && Number.isFinite(v)) out[k] = String(v * scale);
  };
  if (f.sector !== "") out["sector"] = f.sector;
  put("mcap_min", f.mcapMinBn, 1e9);
  put("pe_min", f.peMin);
  put("pe_max", f.peMax);
  put("div_yield_min", f.divYieldMin);
  put("chg_min", f.chgMin);
  put("chg_max", f.chgMax);
  put("volume_min", f.volumeMinM, 1e6);
  return out;
}

export function queryScreen(hub: DataHubClient, f: ScreenFilters, nowMs: number): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({ kind: "dataset", dataset: DATASET_SCREEN, key: `EQS.${f.market}`, params: screenParams(f), asOfUtc: new Date(nowMs).toISOString() });
}

export function decodeScreen(buffer: ArrayBuffer): { status: EqStatus; rows: ScreenRow[] } {
  const { rows, metadata } = decodeTable(buffer);
  const out: ScreenRow[] = [];
  for (const r of rows) {
    const ticker = str(r["ticker"]);
    const exchange = str(r["exchange"]);
    if (ticker === null || exchange === null) continue;
    out.push({
      ticker,
      exchange,
      vendorSymbol: str(r["vendor_symbol"]) ?? "",
      name: str(r["name"]),
      sector: str(r["sector"]),
      industry: str(r["industry"]),
      currency: str(r["currency"]),
      last: num(r["last"]),
      chgPct: num(r["chg_pct"]),
      volume: num(r["volume"]),
      mcapUsd: num(r["mcap_usd"]),
      pe: num(r["pe"]),
      divYieldPct: num(r["div_yield_pct"]),
      perfYtdPct: num(r["perf_ytd_pct"]),
    });
  }
  return { status: decodeStatus(metadata), rows: out };
}

// ---- batch H: EM, EVT, GICS ------------------------------------------------------------------------------

export const DATASET_MODEL = "eq.model";
export const DATASET_EVENTS = "eq.events";
export const DATASET_SECTORS = "eq.sectors";

/** One column of the earnings model: a reported period or a consensus estimate. */
export interface ModelRow {
  readonly period: string;
  readonly kind: "quarter" | "year";
  readonly status: "reported" | "estimate";
  /** The source's period code of an estimate (`0q`, `+1y`). */
  readonly code: string | null;
  readonly endDate: string | null;
  readonly epsActual: number | null;
  readonly epsEstimate: number | null;
  readonly epsLow: number | null;
  readonly epsHigh: number | null;
  /** Fraction. */
  readonly surprisePct: number | null;
  readonly revenueActual: number | null;
  readonly earningsActual: number | null;
  readonly revenueEstimate: number | null;
  readonly revenueLow: number | null;
  readonly revenueHigh: number | null;
  /** Fraction. */
  readonly epsGrowth: number | null;
  /** Fraction. */
  readonly revenueGrowth: number | null;
  readonly analysts: number | null;
  readonly eps30dAgo: number | null;
}

export function decodeModel(buffer: ArrayBuffer): { status: EqStatus; model: ModelRow[] } {
  const { rows, metadata } = decodeTable(buffer);
  return {
    status: decodeStatus(metadata),
    model: rows.map((r) => ({
      period: str(r["period"]) ?? "",
      kind: r["kind"] === "year" ? "year" : "quarter",
      status: r["status"] === "estimate" ? "estimate" : "reported",
      code: str(r["code"]),
      endDate: str(r["end_date"]),
      epsActual: num(r["eps_actual"]),
      epsEstimate: num(r["eps_estimate"]),
      epsLow: num(r["eps_low"]),
      epsHigh: num(r["eps_high"]),
      surprisePct: num(r["surprise_pct"]),
      revenueActual: num(r["revenue_actual"]),
      earningsActual: num(r["earnings_actual"]),
      revenueEstimate: num(r["revenue_estimate"]),
      revenueLow: num(r["revenue_low"]),
      revenueHigh: num(r["revenue_high"]),
      epsGrowth: num(r["eps_growth"]),
      revenueGrowth: num(r["revenue_growth"]),
      analysts: num(r["analysts"]),
      eps30dAgo: num(r["eps_30d_ago"]),
    })),
  };
}

/** One corporate event: a dated source event (personal use) or a stored filing. */
export interface CorpEvent {
  readonly date: string;
  readonly endDate: string | null;
  /** `earnings`, `ex_dividend`, `dividend_pay`, `dividend`, `split` or `filing`. */
  readonly kind: string;
  readonly title: string;
  readonly value: number | null;
  readonly estimated: boolean;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly knownAt: string | null;
  readonly detail: string | null;
}

export function decodeEvents(buffer: ArrayBuffer): { status: EqStatus; events: CorpEvent[]; filings: number } {
  const { rows, metadata } = decodeTable(buffer);
  let filings = 0;
  try {
    const v: unknown = JSON.parse(metadata.get(STATUS_KEY) ?? "{}");
    if (typeof v === "object" && v !== null) filings = jNum((v as Json)["filings"]) ?? 0;
  } catch {
    filings = 0;
  }
  return {
    status: decodeStatus(metadata),
    filings,
    events: rows
      .map((r) => ({
        date: str(r["date"]) ?? "",
        endDate: str(r["end_date"]),
        kind: str(r["kind"]) ?? "",
        title: str(r["title"]) ?? "",
        value: num(r["value"]),
        estimated: r["estimated"] === true,
        source: str(r["source"]),
        personalUse: r["personal_use"] === true,
        knownAt: str(r["known_at"]),
        detail: str(r["detail"]),
      }))
      .filter((e) => e.date !== ""),
  };
}

/** A sector (industry null) or one of its industries, in the screener's own taxonomy. */
export interface SectorGroup {
  readonly sector: string;
  readonly industry: string | null;
  readonly members: number;
  readonly mcapUsd: number | null;
  readonly chgPct: number | null;
  readonly perfYtdPct: number | null;
  readonly peMedian: number | null;
  readonly leaders: string;
}

export interface SectorTree {
  readonly status: EqStatus;
  readonly groups: SectorGroup[];
  readonly focusSector: string | null;
  readonly focusIndustry: string | null;
}

export function decodeSectors(buffer: ArrayBuffer): SectorTree {
  const { rows, metadata } = decodeTable(buffer);
  let j: Json = {};
  try {
    const v: unknown = JSON.parse(metadata.get(STATUS_KEY) ?? "{}");
    if (typeof v === "object" && v !== null) j = v as Json;
  } catch {
    j = {};
  }
  return {
    status: decodeStatus(metadata),
    focusSector: jStr(j["focus_sector"]),
    focusIndustry: jStr(j["focus_industry"]),
    groups: rows
      .filter((r) => str(r["sector"]) !== null)
      .map((r) => ({
        sector: str(r["sector"]) ?? "",
        industry: str(r["industry"]),
        members: num(r["members"]) ?? 0,
        mcapUsd: num(r["mcap_usd"]),
        chgPct: num(r["chg_pct"]),
        perfYtdPct: num(r["perf_ytd_pct"]),
        peMedian: num(r["pe_median"]),
        leaders: str(r["leaders"]) ?? "",
      })),
  };
}

export function querySectors(hub: DataHubClient, market: "US" | "BR", focus: string | null, nowMs: number): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({
    kind: "dataset",
    dataset: DATASET_SECTORS,
    key: `GICS.${market}`,
    params: focus === null ? {} : { focus },
    asOfUtc: new Date(nowMs).toISOString(),
  });
}
