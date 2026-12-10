// C1 datasets of the derivatives / FX pack (SPEC-0021 A5), served by the host through `fetch_dataset_arrow`:
// decoders and query helpers. Pure apart from the hub call. Missing numbers stay null (shown as "—").
import type { DataHubClient } from "../../../registry/contracts";
import { decodeTable, num, str, type Cell } from "../../monitors/data/arrow";

export const DS_OPT_CHAIN = "opt.chain";
export const DS_OPT_OVERVIEW = "opt.overview";
export const DS_FX = "fx.snapshot";
export const DS_PERP_BOOK = "perp.book";
export const DS_PERP_TRADES = "perp.trades";
export const DS_PERP_FUNDING = "perp.funding";
export const DS_PERP_CONTEXT = "perp.context";
export const DS_ALLQ = "allq.quotes";
export const FX_DEFAULT = "FX.DEFAULT";
export const STATUS_KEY = "sentinel.status";

type Json = Record<string, unknown>;

const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);
const bool = (v: Cell | undefined): boolean | null => (typeof v === "boolean" ? v : null);

function statusOf(metadata: ReadonlyMap<string, string>): Json {
  try {
    const parsed: unknown = JSON.parse(metadata.get(STATUS_KEY) ?? "{}");
    return typeof parsed === "object" && parsed !== null ? (parsed as Json) : {};
  } catch {
    return {};
  }
}

/** Queries a dataset at "now" (Rule D3: the host withholds values captured after the cutoff). */
export function queryDataset(hub: DataHubClient, dataset: string, key: string, nowMs: number, params: Readonly<Record<string, string>> = {}): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({ kind: "dataset", dataset, key, params, asOfUtc: new Date(nowMs).toISOString() });
}

export type SourceState = "live" | "eod" | "pending" | "unavailable";

export interface Source {
  readonly state: SourceState;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly knownAtMs: number | null;
}

function sourceOf(j: Json): Source {
  const s = jStr(j["state"]);
  return {
    state: s === "live" || s === "eod" || s === "pending" ? s : "unavailable",
    reason: jStr(j["reason"]),
    source: jStr(j["source"]),
    personalUse: j["personal_use"] === true,
    knownAtMs: jNum(j["known_at_ms"]),
  };
}

// ---------------------------------------------------------------------------------------------- options

export type Side = "call" | "put";

export interface Contract {
  readonly contract: string;
  readonly side: Side;
  readonly strike: number;
  readonly bid: number | null;
  readonly ask: number | null;
  readonly last: number | null;
  readonly change: number | null;
  readonly volume: number | null;
  readonly openInterest: number | null;
  readonly iv: number | null;
  readonly itm: boolean | null;
}

export interface Underlying {
  readonly price: number | null;
  readonly prevClose: number | null;
  readonly currency: string | null;
  readonly name: string | null;
}

export interface Chain extends Source {
  readonly symbol: string;
  readonly refreshing: boolean;
  readonly underlying: Underlying;
  /** Unix seconds, ascending. */
  readonly expiries: readonly number[];
  readonly expiry: number | null;
  readonly contracts: readonly Contract[];
}

function underlyingOf(v: unknown): Underlying {
  const u = typeof v === "object" && v !== null ? (v as Json) : {};
  return { price: jNum(u["price"]), prevClose: jNum(u["prev_close"]), currency: jStr(u["currency"]), name: jStr(u["name"]) };
}

const numbers = (v: unknown): number[] => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number" && Number.isFinite(x)) : []);

export function decodeChain(buffer: ArrayBuffer): Chain {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusOf(metadata);
  const contracts: Contract[] = [];
  for (const r of rows) {
    const side = str(r["side"]);
    const strike = num(r["strike"]);
    const contract = str(r["contract"]);
    if ((side !== "call" && side !== "put") || strike === null || contract === null) continue;
    contracts.push({
      contract,
      side,
      strike,
      bid: num(r["bid"]),
      ask: num(r["ask"]),
      last: num(r["last"]),
      change: num(r["change"]),
      volume: num(r["volume"]),
      openInterest: num(r["open_interest"]),
      iv: num(r["iv"]),
      itm: bool(r["itm"]),
    });
  }
  return {
    ...sourceOf(j),
    symbol: jStr(j["symbol"]) ?? "",
    refreshing: j["refreshing"] === true,
    underlying: underlyingOf(j["underlying"]),
    expiries: numbers(j["expiries"]),
    expiry: jNum(j["expiry"]),
    contracts,
  };
}

/** One strike of a two-sided chain. */
export interface StrikeRow {
  readonly strike: number;
  readonly call: Contract | null;
  readonly put: Contract | null;
}

/** Calls and puts side by side, ascending strike. */
export function strikeRows(contracts: readonly Contract[]): StrikeRow[] {
  const by = new Map<number, { call: Contract | null; put: Contract | null }>();
  for (const c of contracts) {
    const row = by.get(c.strike) ?? { call: null, put: null };
    row[c.side] = c;
    by.set(c.strike, row);
  }
  return [...by.entries()].sort((a, b) => a[0] - b[0]).map(([strike, r]) => ({ strike, ...r }));
}

/** Mid of a quote; null without both sides. */
export function mid(c: Contract | null): number | null {
  return c !== null && c.bid !== null && c.ask !== null ? (c.bid + c.ask) / 2 : null;
}

export interface SmilePoint {
  readonly strike: number;
  readonly callIv: number | null;
  readonly putIv: number | null;
}

export interface ExpirySummary {
  readonly expiry: number;
  readonly callVolume: number;
  readonly putVolume: number;
  readonly callOpenInterest: number;
  readonly putOpenInterest: number;
  readonly atmIv: number | null;
  readonly smile: readonly SmilePoint[];
}

export interface Overview extends Source {
  readonly symbol: string;
  readonly refreshing: boolean;
  readonly underlying: Underlying;
  readonly summaries: readonly ExpirySummary[];
}

export function decodeOverview(buffer: ArrayBuffer): Overview {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusOf(metadata);
  const smiles = new Map<number, SmilePoint[]>();
  for (const r of rows) {
    const e = num(r["expiry_s"]);
    const k = num(r["strike"]);
    if (e === null || k === null) continue;
    const list = smiles.get(e) ?? [];
    list.push({ strike: k, callIv: num(r["call_iv"]), putIv: num(r["put_iv"]) });
    smiles.set(e, list);
  }
  const raw = Array.isArray(j["summaries"]) ? (j["summaries"] as unknown[]) : [];
  const summaries: ExpirySummary[] = raw
    .filter((s): s is Json => typeof s === "object" && s !== null)
    .flatMap((s) => {
      const expiry = jNum(s["expiry"]);
      if (expiry === null) return [];
      return [
        {
          expiry,
          callVolume: jNum(s["call_volume"]) ?? 0,
          putVolume: jNum(s["put_volume"]) ?? 0,
          callOpenInterest: jNum(s["call_open_interest"]) ?? 0,
          putOpenInterest: jNum(s["put_open_interest"]) ?? 0,
          atmIv: jNum(s["atm_iv"]),
          smile: (smiles.get(expiry) ?? []).sort((a, b) => a.strike - b.strike),
        },
      ];
    });
  return { ...sourceOf(j), symbol: jStr(j["symbol"]) ?? "", refreshing: j["refreshing"] === true, underlying: underlyingOf(j["underlying"]), summaries };
}

/** Put/call ratio, null when there are no calls. */
export function putCall(put: number, call: number): number | null {
  return call > 0 ? put / call : null;
}

// --------------------------------------------------------------------------------------------------- FX

export interface FxRow {
  readonly pair: string;
  readonly base: string;
  readonly quote: string;
  readonly group: string;
  readonly state: SourceState;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly last: number | null;
  readonly prevClose: number | null;
  readonly open: number | null;
  readonly dayHigh: number | null;
  readonly dayLow: number | null;
  readonly yearHigh: number | null;
  readonly yearLow: number | null;
  readonly refDate: string | null;
  readonly knownAtMs: number | null;
}

export interface FxSnapshot {
  readonly refreshing: boolean;
  readonly rows: readonly FxRow[];
}

const stateOf = (v: Cell | undefined): SourceState => (v === "live" || v === "eod" || v === "pending" ? v : "unavailable");

export function decodeFx(buffer: ArrayBuffer): FxSnapshot {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusOf(metadata);
  const out: FxRow[] = [];
  for (const r of rows) {
    const pair = str(r["pair"]);
    const base = str(r["base"]);
    const quote = str(r["quote"]);
    if (pair === null || base === null || quote === null) continue;
    out.push({
      pair,
      base,
      quote,
      group: str(r["group"]) ?? "",
      state: stateOf(r["state"]),
      reason: str(r["reason"]),
      source: str(r["source"]),
      personalUse: r["personal_use"] === true,
      last: num(r["last"]),
      prevClose: num(r["prev_close"]),
      open: num(r["open"]),
      dayHigh: num(r["day_high"]),
      dayLow: num(r["day_low"]),
      yearHigh: num(r["year_high"]),
      yearLow: num(r["year_low"]),
      refDate: str(r["ref_date"]),
      knownAtMs: num(r["known_at_ms"]),
    });
  }
  return { refreshing: j["refreshing"] === true, rows: out };
}

/** Currencies of the cross matrix, in display order. */
export const MATRIX_CCYS = ["USD", "EUR", "GBP", "JPY", "CHF", "CAD", "AUD", "CNY", "MXN", "BRL"] as const;

/**
 * Cross-rate matrix from the pairs: `cell[a][b]` = units of `b` per one `a`, derived through USD from the
 * USD legs (`EURUSD`, `USDJPY`, …); a currency without a USD leg has a null row and column.
 */
export function crossMatrix(rows: readonly FxRow[], ccys: readonly string[] = MATRIX_CCYS): (number | null)[][] {
  // usdPer[c] = USD per one unit of c.
  const usdPer = new Map<string, number>([["USD", 1]]);
  for (const r of rows) {
    if (r.last === null || r.last <= 0) continue;
    if (r.quote === "USD") usdPer.set(r.base, r.last);
    else if (r.base === "USD") usdPer.set(r.quote, 1 / r.last);
  }
  return ccys.map((a) =>
    ccys.map((b) => {
      const ua = usdPer.get(a);
      const ub = usdPer.get(b);
      return ua === undefined || ub === undefined ? null : ua / ub;
    }),
  );
}

// ------------------------------------------------------------------------------------------------ perps

export interface PerpContext {
  readonly venue: string;
  readonly coin: string;
  readonly refreshing: boolean;
  readonly state: SourceState;
  readonly reason: string | null;
  readonly mark: number | null;
  readonly oracle: number | null;
  readonly mid: number | null;
  readonly fundingRate: number | null;
  readonly funding8h: number | null;
  readonly fundingApr: number | null;
  readonly premium: number | null;
  readonly openInterestBase: number | null;
  readonly openInterestUsd: number | null;
  readonly prevDayPx: number | null;
  readonly dayNotionalVolume: number | null;
  readonly knownAtMs: number | null;
  readonly bookAtMs: number | null;
  readonly bookKnownAtMs: number | null;
  readonly tradesKnownAtMs: number | null;
  readonly fundingKnownAtMs: number | null;
}

function perpContextOf(j: Json): PerpContext {
  const s = jStr(j["state"]);
  return {
    venue: jStr(j["venue"]) ?? "hyperliquid",
    coin: jStr(j["coin"]) ?? "",
    refreshing: j["refreshing"] === true,
    state: s === "live" || s === "eod" || s === "pending" ? s : "unavailable",
    reason: jStr(j["reason"]),
    mark: jNum(j["mark"]),
    oracle: jNum(j["oracle"]),
    mid: jNum(j["mid"]),
    fundingRate: jNum(j["funding_rate"]),
    funding8h: jNum(j["funding_8h"]),
    fundingApr: jNum(j["funding_apr"]),
    premium: jNum(j["premium"]),
    openInterestBase: jNum(j["open_interest_base"]),
    openInterestUsd: jNum(j["open_interest_usd"]),
    prevDayPx: jNum(j["prev_day_px"]),
    dayNotionalVolume: jNum(j["day_notional_volume"]),
    knownAtMs: jNum(j["known_at_ms"]),
    bookAtMs: jNum(j["book_at_ms"]),
    bookKnownAtMs: jNum(j["book_known_at_ms"]),
    tradesKnownAtMs: jNum(j["trades_known_at_ms"]),
    fundingKnownAtMs: jNum(j["funding_known_at_ms"]),
  };
}

export interface BookLevel {
  readonly side: "bid" | "ask";
  readonly level: number;
  readonly px: number;
  readonly sz: number;
  readonly orders: number | null;
}

export function decodeBook(buffer: ArrayBuffer): { readonly context: PerpContext; readonly bids: BookLevel[]; readonly asks: BookLevel[] } {
  const { rows, metadata } = decodeTable(buffer);
  const bids: BookLevel[] = [];
  const asks: BookLevel[] = [];
  for (const r of rows) {
    const side = str(r["side"]);
    const px = num(r["px"]);
    const sz = num(r["sz"]);
    if ((side !== "bid" && side !== "ask") || px === null || sz === null) continue;
    const l: BookLevel = { side, level: num(r["level"]) ?? 0, px, sz, orders: num(r["orders"]) };
    (side === "bid" ? bids : asks).push(l);
  }
  bids.sort((a, b) => b.px - a.px);
  asks.sort((a, b) => a.px - b.px);
  return { context: perpContextOf(statusOf(metadata)), bids, asks };
}

export interface Trade {
  readonly atMs: number;
  readonly px: number;
  readonly sz: number;
  readonly buy: boolean;
}

export function decodeTrades(buffer: ArrayBuffer): { readonly context: PerpContext; readonly trades: Trade[] } {
  const { rows, metadata } = decodeTable(buffer);
  const trades: Trade[] = [];
  for (const r of rows) {
    const atMs = num(r["at_ms"]);
    const px = num(r["px"]);
    const sz = num(r["sz"]);
    const buy = bool(r["buy"]);
    if (atMs === null || px === null || sz === null || buy === null) continue;
    trades.push({ atMs, px, sz, buy });
  }
  trades.sort((a, b) => b.atMs - a.atMs);
  return { context: perpContextOf(statusOf(metadata)), trades };
}

export interface FundingPoint {
  readonly atMs: number;
  readonly rate: number;
  readonly premium: number | null;
}

export function decodeFunding(buffer: ArrayBuffer): { readonly context: PerpContext; readonly funding: FundingPoint[] } {
  const { rows, metadata } = decodeTable(buffer);
  const funding: FundingPoint[] = [];
  for (const r of rows) {
    const atMs = num(r["at_ms"]);
    const rate = num(r["rate"]);
    if (atMs === null || rate === null) continue;
    funding.push({ atMs, rate, premium: num(r["premium"]) });
  }
  funding.sort((a, b) => a.atMs - b.atMs);
  return { context: perpContextOf(statusOf(metadata)), funding };
}

/** Cumulative depth (base units) per level, best first. */
export function cumulative(levels: readonly BookLevel[]): number[] {
  let acc = 0;
  return levels.map((l) => (acc += l.sz));
}

// ------------------------------------------------------------------------------------------------- ALLQ

export interface VenueQuote {
  readonly venue: string;
  readonly instrument: string;
  readonly kind: string;
  readonly currency: string | null;
  readonly state: SourceState;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly last: number | null;
  readonly prevClose: number | null;
  readonly mark: number | null;
  readonly indexPrice: number | null;
  readonly funding8h: number | null;
  readonly openInterestUsd: number | null;
  readonly sharesPerUnit: number | null;
  readonly knownAtMs: number | null;
}

export interface AllQuotes {
  readonly symbol: string;
  readonly assetClass: string;
  readonly refreshing: boolean;
  readonly usdBrl: number | null;
  readonly rows: readonly VenueQuote[];
}

export function decodeAllQuotes(buffer: ArrayBuffer): AllQuotes {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusOf(metadata);
  const out: VenueQuote[] = [];
  for (const r of rows) {
    const venue = str(r["venue"]);
    const instrument = str(r["instrument"]);
    if (venue === null || instrument === null) continue;
    out.push({
      venue,
      instrument,
      kind: str(r["kind"]) ?? "",
      currency: str(r["currency"]),
      state: stateOf(r["state"]),
      reason: str(r["reason"]),
      source: str(r["source"]),
      personalUse: r["personal_use"] === true,
      last: num(r["last"]),
      prevClose: num(r["prev_close"]),
      mark: num(r["mark"]),
      indexPrice: num(r["index_price"]),
      funding8h: num(r["funding_8h"]),
      openInterestUsd: num(r["open_interest_usd"]),
      sharesPerUnit: num(r["shares_per_unit"]),
      knownAtMs: num(r["known_at_ms"]),
    });
  }
  return { symbol: jStr(j["symbol"]) ?? "", assetClass: jStr(j["asset_class"]) ?? "", refreshing: j["refreshing"] === true, usdBrl: jNum(j["usd_brl"]), rows: out };
}

/**
 * A line's price per primary share in USD (cross-listing parity): BRL lines convert at `usdBrl`, ADR lines divide
 * by their share ratio. Null when a ratio or the rate is unknown.
 */
export function parityUsd(q: VenueQuote, usdBrl: number | null): number | null {
  if (q.last === null || q.sharesPerUnit === null || q.sharesPerUnit <= 0) return null;
  const perShare = q.last / q.sharesPerUnit;
  if (q.currency === "BRL") return usdBrl !== null && usdBrl > 0 ? perShare / usdBrl : null;
  return q.currency === "USD" || q.currency === null ? perShare : null;
}
