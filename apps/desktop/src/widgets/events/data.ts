// C1 datasets of the news / events / prediction pack (SPEC-0021 A7), served by the host through
// `fetch_dataset_arrow`: decoders and query helpers. Pure apart from the hub call. Missing numbers stay null
// (shown as "—"). Each answer's state rides the schema metadata `sentinel.status`.
import type { DataHubClient } from "../../registry/contracts";
import { decodeTable, num, str } from "../monitors/data/arrow";

export const DS_PRED_MARKETS = "pred.markets";
export const DS_PRED_BOOK = "pred.book";
export const DS_PRED_HISTORY = "pred.history";
export const DS_IPO = "ipo.calendar";
export const DS_HALTS = "halt.list";
export const DS_TREND = "trend.list";

export type Venue = "kalshi" | "polymarket";
/** `PRED` (SPEC-0036): the unified board, both venues in one ranking. */
export type BoardVenue = Venue | "all";
export const isVenue = (v: string | null): v is Venue => v === "kalshi" || v === "polymarket";
export const PRED_CATEGORIES = ["TOP", "FED", "INFL", "ECON", "BRAZIL", "POLITICS", "GEO", "CRYPTO"] as const;
export const PRED_RANGES = ["1D", "1W", "1M", "MAX"] as const;

type Json = Record<string, unknown>;
const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);

function statusOf(metadata: ReadonlyMap<string, string>): Json {
  try {
    const parsed: unknown = JSON.parse(metadata.get("sentinel.status") ?? "{}");
    return typeof parsed === "object" && parsed !== null ? (parsed as Json) : {};
  } catch {
    return {};
  }
}

/** Queries a dataset at "now" (Rule D3: the host withholds values captured after the cutoff). */
export function queryAt(hub: DataHubClient, dataset: string, key: string, nowMs: number, params: Readonly<Record<string, string>> = {}): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({ kind: "dataset", dataset, key, params, asOfUtc: new Date(nowMs).toISOString() });
}

export interface Status {
  readonly state: "live" | "eod" | "pending" | "unavailable";
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly knownAtMs: number | null;
  readonly refreshing: boolean;
}

function status(j: Json): Status {
  const s = jStr(j["state"]);
  return {
    state: s === "live" || s === "eod" || s === "pending" ? s : "unavailable",
    reason: jStr(j["reason"]),
    source: jStr(j["source"]),
    personalUse: j["personal_use"] === true,
    knownAtMs: jNum(j["known_at_ms"]),
    refreshing: j["refreshing"] === true,
  };
}

// ---------------------------------------------------------------------------------------------- prediction

export interface PredMarket {
  readonly eventId: string;
  readonly eventTitle: string;
  readonly marketId: string;
  readonly outcome: string;
  readonly category: string | null;
  /** Displayed probability `0..=1`. */
  readonly probability: number | null;
  readonly bid: number | null;
  readonly ask: number | null;
  readonly last: number | null;
  readonly change24h: number | null;
  readonly volume: number | null;
  readonly volume24h: number | null;
  readonly liquidity: number | null;
  readonly openInterest: number | null;
  readonly closeMs: number | null;
  readonly url: string | null;
  readonly bookKey: string | null;
  /** The row's venue (always present from the host; null from an older host). */
  readonly venue: Venue | null;
  /** `contracts` (Kalshi) or `usd` (Polymarket), per row. */
  readonly volumeUnit: string | null;
  /** 24 h volume in US$ notional (Kalshi: contracts × price). */
  readonly volume24hUsd: number | null;
}

export interface PredMarkets extends Status {
  readonly venue: string;
  readonly category: string | null;
  /** `contracts` (Kalshi) or `usd` (Polymarket). */
  readonly volumeUnit: string | null;
  readonly markets: readonly PredMarket[];
  /** The unified board (`all`): one status per venue, `source` naming it. */
  readonly venues: readonly Status[];
}

export function decodePredMarkets(buffer: ArrayBuffer): PredMarkets {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusOf(metadata);
  const markets: PredMarket[] = [];
  for (const r of rows) {
    const marketId = str(r["market_id"]);
    const eventTitle = str(r["event_title"]);
    if (marketId === null || eventTitle === null) continue;
    markets.push({
      eventId: str(r["event_id"]) ?? "",
      eventTitle,
      marketId,
      outcome: str(r["outcome"]) ?? "",
      category: str(r["category"]),
      probability: num(r["probability"]),
      bid: num(r["bid"]),
      ask: num(r["ask"]),
      last: num(r["last"]),
      change24h: num(r["change_24h"]),
      volume: num(r["volume"]),
      volume24h: num(r["volume_24h"]),
      liquidity: num(r["liquidity"]),
      openInterest: num(r["open_interest"]),
      closeMs: num(r["close_ms"]),
      url: str(r["url"]),
      bookKey: str(r["book_key"]),
      venue: ((v) => (isVenue(v) ? v : null))(str(r["venue"])),
      volumeUnit: str(r["volume_unit"]),
      volume24hUsd: num(r["volume_24h_usd"]),
    });
  }
  const venues = Array.isArray(j["venues"]) ? (j["venues"] as unknown[]).filter((v): v is Json => typeof v === "object" && v !== null).map(status) : [];
  return { ...status(j), venue: jStr(j["venue"]) ?? "", category: jStr(j["category"]), volumeUnit: jStr(j["volume_unit"]), markets, venues };
}

export interface Level {
  readonly price: number;
  readonly size: number;
}

export interface PredBook extends Status {
  /** Best first. */
  readonly bids: readonly Level[];
  readonly asks: readonly Level[];
}

export function decodePredBook(buffer: ArrayBuffer): PredBook {
  const { rows, metadata } = decodeTable(buffer);
  const bids: Level[] = [];
  const asks: Level[] = [];
  for (const r of rows) {
    const price = num(r["price"]);
    const size = num(r["size"]);
    if (price === null || size === null) continue;
    if (str(r["side"]) === "bid") bids.push({ price, size });
    else if (str(r["side"]) === "ask") asks.push({ price, size });
  }
  return { ...status(statusOf(metadata)), bids, asks };
}

export interface PredHistory extends Status {
  readonly points: readonly { readonly atMs: number; readonly probability: number }[];
}

export function decodePredHistory(buffer: ArrayBuffer): PredHistory {
  const { rows, metadata } = decodeTable(buffer);
  const points: { atMs: number; probability: number }[] = [];
  for (const r of rows) {
    const atMs = num(r["at_ms"]);
    const probability = num(r["probability"]);
    if (atMs !== null && probability !== null) points.push({ atMs, probability });
  }
  points.sort((a, b) => a.atMs - b.atMs);
  return { ...status(statusOf(metadata)), points };
}

/** `"kalshi:KXFED-26DEC-T4.00"`: the dataset key of a market's book or history. */
export const bookKeyOf = (venue: Venue, bookKey: string): string => `${venue}:${bookKey}`;

// ---------------------------------------------------------------------------------------------- events

export interface IpoRow {
  readonly status: string;
  readonly symbol: string | null;
  readonly company: string;
  readonly exchange: string | null;
  readonly price: number | null;
  readonly priceRange: string | null;
  readonly shares: number | null;
  readonly amount: number | null;
  readonly date: string | null;
}

export interface HaltRow {
  readonly symbol: string;
  readonly name: string | null;
  readonly market: string | null;
  readonly reason: string;
  readonly haltedMs: number | null;
  readonly resumeQuoteMs: number | null;
  readonly resumedMs: number | null;
}

export interface TrendRow {
  readonly rank: number;
  readonly symbol: string;
  readonly name: string | null;
  readonly price: number | null;
  /** Fraction (0.012 = +1.2 %). */
  readonly changePct: number | null;
  readonly volume: number | null;
  readonly marketCap: number | null;
  readonly currency: string | null;
}

export interface Events<R> extends Status {
  readonly rows: readonly R[];
}

export function decodeIpos(buffer: ArrayBuffer): Events<IpoRow> {
  const { rows, metadata } = decodeTable(buffer);
  const out: IpoRow[] = [];
  for (const r of rows) {
    const company = str(r["company"]);
    if (company === null) continue;
    out.push({
      status: str(r["status"]) ?? "",
      symbol: str(r["symbol"]),
      company,
      exchange: str(r["exchange"]),
      price: num(r["price"]),
      priceRange: str(r["price_range"]),
      shares: num(r["shares"]),
      amount: num(r["amount"]),
      date: str(r["date"]),
    });
  }
  return { ...status(statusOf(metadata)), rows: out };
}

export function decodeHalts(buffer: ArrayBuffer): Events<HaltRow> {
  const { rows, metadata } = decodeTable(buffer);
  const out: HaltRow[] = [];
  for (const r of rows) {
    const symbol = str(r["symbol"]);
    if (symbol === null) continue;
    out.push({
      symbol,
      name: str(r["name"]),
      market: str(r["market"]),
      reason: str(r["reason"]) ?? "",
      haltedMs: num(r["halted_ms"]),
      resumeQuoteMs: num(r["resume_quote_ms"]),
      resumedMs: num(r["resumed_ms"]),
    });
  }
  out.sort((a, b) => (b.haltedMs ?? 0) - (a.haltedMs ?? 0));
  return { ...status(statusOf(metadata)), rows: out };
}

export function decodeTrending(buffer: ArrayBuffer): Events<TrendRow> {
  const { rows, metadata } = decodeTable(buffer);
  const out: TrendRow[] = [];
  for (const r of rows) {
    const symbol = str(r["symbol"]);
    const rank = num(r["rank"]);
    if (symbol === null || rank === null) continue;
    out.push({
      rank,
      symbol,
      name: str(r["name"]),
      price: num(r["price"]),
      changePct: num(r["change_pct"]),
      volume: num(r["volume"]),
      marketCap: num(r["market_cap"]),
      currency: str(r["currency"]),
    });
  }
  out.sort((a, b) => a.rank - b.rank);
  return { ...status(statusOf(metadata)), rows: out };
}

/** IPO status labels, in display order. */
export const IPO_STATUSES: readonly { id: string; label: string }[] = [
  { id: "upcoming", label: "Upcoming" },
  { id: "priced", label: "Priced" },
  { id: "filed", label: "Filed" },
  { id: "withdrawn", label: "Withdrawn" },
];

/** Nasdaq Trader halt reason codes as words (the common ones; others show their code). */
export const HALT_REASONS: Readonly<Record<string, string>> = {
  T1: "News pending",
  T2: "News released",
  T3: "News and resumption times",
  T5: "Single-stock pause",
  T6: "Extraordinary activity",
  T8: "ETF",
  T12: "Information requested",
  H4: "Non-compliance",
  H9: "Not current",
  H10: "SEC suspension",
  H11: "Regulatory concern",
  LUDP: "Volatility pause (LULD)",
  LUDS: "Volatility pause, straddle",
  MWC1: "Market-wide breaker L1",
  MWC2: "Market-wide breaker L2",
  MWC3: "Market-wide breaker L3",
  M: "Volatility pause",
  IPO1: "IPO not yet trading",
  IPOQ: "IPO quote-only",
  IPOE: "IPO positioning extension",
  D: "Security deletion",
};

export const haltReasonText = (code: string): string => (HALT_REASONS[code] === undefined ? code : `${HALT_REASONS[code]} (${code})`);
