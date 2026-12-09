// C1 dataset ids and typed decoders of the monitors pack (SPEC-0021 §4.2; SPEC-0011 §4.8.4 Amendment).
// `mkt.index_snapshot` (SPEC-0021 A2) is the host's WEI snapshot: one row per index with its level,
// session, reference closes, provenance and state. `mkt.bars_sparse` carries the sparkline closes.
import type { DataHubClient } from "../../../registry/contracts";
import { decodeTable, num, str, type Row } from "./arrow";

export const DATASET_INDEX_SNAPSHOT = "mkt.index_snapshot";
export const DATASET_BARS_SPARSE = "mkt.bars_sparse";

/** Use class of a row served by a personal-use source (the host's `sentinel.use_class` label). */
export const USE_CLASS_KEY = "sentinel.use_class";
export const PERSONAL_USE = "personal_use";

export type IndexRowState = "live" | "eod" | "pending" | "unavailable";

export interface IndexSnapshotRow {
  readonly instrument: string;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly state: IndexRowState;
  readonly reason: string | null;
  readonly last: number | null;
  /** Epoch ms of the last level. */
  readonly lastMs: number | null;
  readonly sessionDate: string | null;
  readonly prevClose: number | null;
  readonly open: number | null;
  readonly dayHigh: number | null;
  readonly dayLow: number | null;
  readonly ytdBase: number | null;
  readonly close5d: number | null;
  readonly close1m: number | null;
  readonly close3m: number | null;
  readonly close1y: number | null;
  /** Annualized realized volatility (fraction). */
  readonly vol30d: number | null;
  /** 50- and 200-session simple moving averages of the daily close (GLCO). */
  readonly ma50: number | null;
  readonly ma200: number | null;
  readonly delayMin: number | null;
  readonly knownAtMs: number | null;
  /** `15m` (two sessions of 15-minute closes) or `1d` (recent daily closes). */
  readonly sparkInterval: string | null;
}

export interface IndexSnapshot {
  readonly rows: readonly IndexSnapshotRow[];
  /** The host is still fetching: ask again shortly. */
  readonly refreshing: boolean;
}

const STATES: ReadonlySet<string> = new Set(["live", "eod", "pending", "unavailable"]);

function snapshotRow(r: Row): IndexSnapshotRow | null {
  const instrument = str(r["instrument"]);
  const state = str(r["state"]);
  if (instrument === null || state === null || !STATES.has(state)) return null;
  return {
    instrument,
    source: str(r["source"]),
    personalUse: r["use_class"] === PERSONAL_USE,
    state: state as IndexRowState,
    reason: str(r["reason"]),
    last: num(r["last"]),
    lastMs: num(r["last_ns"]),
    sessionDate: str(r["session_date"]),
    prevClose: num(r["prev_close"]),
    open: num(r["open"]),
    dayHigh: num(r["day_high"]),
    dayLow: num(r["day_low"]),
    ytdBase: num(r["ytd_base"]),
    close5d: num(r["close_5d"]),
    close1m: num(r["close_1m"]),
    close3m: num(r["close_3m"]),
    close1y: num(r["close_1y"]),
    vol30d: num(r["vol_30d"]),
    ma50: num(r["ma_50"]),
    ma200: num(r["ma_200"]),
    delayMin: num(r["delay_min"]),
    knownAtMs: num(r["known_at_ns"]),
    sparkInterval: str(r["spark_interval"]),
  };
}

/** Decodes `mkt.index_snapshot`; malformed rows are dropped. */
export function decodeIndexSnapshot(buffer: ArrayBuffer): IndexSnapshot {
  const { rows } = decodeTable(buffer);
  const out: IndexSnapshotRow[] = [];
  for (const r of rows) {
    const row = snapshotRow(r);
    if (row !== null) out.push(row);
  }
  return { rows: out, refreshing: rows.some((r) => r["refreshing"] === true) };
}

/** Decodes `mkt.bars_sparse` into closes per instrument, oldest first (epoch ms). */
export function decodeBarsSparse(buffer: ArrayBuffer): Map<string, { readonly ms: number[]; readonly close: number[] }> {
  const { rows } = decodeTable(buffer);
  const out = new Map<string, { ms: number[]; close: number[] }>();
  for (const r of rows) {
    const id = str(r["instrument"]);
    const ns = num(r["ts_ns"]);
    const close = num(r["close"]);
    if (id === null || ns === null || close === null) continue;
    let series = out.get(id);
    if (series === undefined) {
      series = { ms: [], close: [] };
      out.set(id, series);
    }
    series.ms.push(ns / 1e6);
    series.close.push(close);
  }
  for (const s of out.values()) {
    const order = s.ms.map((_, i) => i).sort((a, b) => (s.ms[a] ?? 0) - (s.ms[b] ?? 0));
    const ms = order.map((i) => s.ms[i] ?? 0);
    const close = order.map((i) => s.close[i] ?? 0);
    s.ms.splice(0, s.ms.length, ...ms);
    s.close.splice(0, s.close.length, ...close);
  }
  return out;
}

/** One C1 query of a universe dataset with `asOfUtc` = now (Rule D3). */
export function queryUniverseDataset(hub: DataHubClient, dataset: string, universe: string, nowMs: number, params: Readonly<Record<string, string>> = {}): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({ kind: "dataset", dataset, key: universe, params, asOfUtc: new Date(nowMs).toISOString() });
}

// ---- SPEC-0021 A3: movers, heatmap and grid bars ----------------------------------------------------------
// Each answer's state rides the Arrow schema metadata `sentinel.status` (JSON); rows carry values only.

export const DATASET_MOVERS = "mkt.movers";
export const DATASET_HEATMAP = "mkt.heatmap";
export const DATASET_GRID_BARS = "mkt.grid_bars";
export const STATUS_KEY = "sentinel.status";

export type SourceState = "live" | "eod" | "pending" | "unavailable";

/** Where an answer (or one class / series of it) came from, and why it may be empty. */
export interface SourceStatus {
  readonly state: SourceState;
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  /** Capture time, epoch ms. */
  readonly knownAtMs: number | null;
  readonly delayMin: number | null;
}

type Json = Record<string, unknown>;

function statusJson(metadata: ReadonlyMap<string, string>): Json {
  const raw = metadata.get(STATUS_KEY);
  if (raw === undefined) return {};
  try {
    const v: unknown = JSON.parse(raw);
    return typeof v === "object" && v !== null ? (v as Json) : {};
  } catch {
    return {};
  }
}

const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);
const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

function sourceOf(j: Json): SourceStatus {
  const state = jStr(j["state"]);
  const known = jStr(j["known_at"]);
  const knownMs = known === null ? NaN : Date.parse(known);
  return {
    state: state !== null && STATES.has(state) ? (state as SourceState) : "unavailable",
    reason: jStr(j["reason"]),
    source: jStr(j["source"]),
    personalUse: j["personal_use"] === true,
    knownAtMs: Number.isFinite(knownMs) ? knownMs : null,
    delayMin: jNum(j["delay_minutes"]),
  };
}

export type MoverDirection = "gainers" | "losers" | "active";

export interface MoverRow {
  readonly direction: MoverDirection;
  readonly rank: number;
  readonly instrument: string;
  readonly symbol: string;
  readonly name: string;
  readonly assetClass: string;
  readonly last: number | null;
  /** Percent (2.5 = +2.5 %). */
  readonly chgPct: number;
  readonly net: number | null;
  readonly volume: number | null;
  /** US$ traded value. */
  readonly tradedValue: number | null;
  readonly mcapUsd: number | null;
  readonly currency: string | null;
  readonly sector: string | null;
}

export interface MoversClass extends SourceStatus {
  readonly assetClass: string;
  readonly universeSize: number;
}

export interface Movers {
  readonly market: string;
  readonly window: string;
  readonly refreshing: boolean;
  readonly classes: readonly MoversClass[];
  readonly rows: readonly MoverRow[];
}

const DIRECTIONS: ReadonlySet<string> = new Set(["gainers", "losers", "active"]);

/** Decodes `mkt.movers`; malformed rows are dropped. */
export function decodeMovers(buffer: ArrayBuffer): Movers {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusJson(metadata);
  const classes = Array.isArray(j["classes"]) ? (j["classes"] as unknown[]) : [];
  const out: MoverRow[] = [];
  for (const r of rows) {
    const direction = str(r["direction"]);
    const instrument = str(r["instrument"]);
    const chg = num(r["chg_pct"]);
    const rank = num(r["rank"]);
    if (direction === null || !DIRECTIONS.has(direction) || instrument === null || chg === null || rank === null) continue;
    out.push({
      direction: direction as MoverDirection,
      rank,
      instrument,
      symbol: str(r["symbol"]) ?? instrument,
      name: str(r["name"]) ?? "",
      assetClass: str(r["asset_class"]) ?? "equity",
      last: num(r["last"]),
      chgPct: chg,
      net: num(r["net"]),
      volume: num(r["volume"]),
      tradedValue: num(r["traded_value"]),
      mcapUsd: num(r["mcap_usd"]),
      currency: str(r["currency"]),
      sector: str(r["sector"]),
    });
  }
  return {
    market: jStr(j["market"]) ?? "",
    window: jStr(j["window"]) ?? "",
    refreshing: j["refreshing"] === true,
    classes: classes
      .filter((c): c is Json => typeof c === "object" && c !== null)
      .map((c) => ({ ...sourceOf(c), assetClass: jStr(c["asset_class"]) ?? "", universeSize: jNum(c["universe_size"]) ?? 0 })),
    rows: out,
  };
}

export interface HeatmapRow {
  readonly instrument: string;
  readonly symbol: string;
  readonly name: string;
  readonly sector: string;
  readonly industry: string;
  readonly last: number | null;
  /** Percent. */
  readonly chgPct: number | null;
  readonly chgVsIndexPct: number | null;
  readonly ytdPct: number | null;
  readonly volume: number | null;
  readonly relVolume: number | null;
  /** Market cap in the listing currency (tile size). */
  readonly mcap: number | null;
  readonly currency: string | null;
}

export interface Heatmap {
  readonly index: string;
  readonly refreshing: boolean;
  readonly source: SourceStatus;
  readonly indexChgPct: number | null;
  readonly rows: readonly HeatmapRow[];
}

/** Decodes `mkt.heatmap`; rows without an id are dropped. */
export function decodeHeatmap(buffer: ArrayBuffer): Heatmap {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusJson(metadata);
  const out: HeatmapRow[] = [];
  for (const r of rows) {
    const instrument = str(r["instrument"]);
    if (instrument === null) continue;
    out.push({
      instrument,
      symbol: str(r["symbol"]) ?? instrument,
      name: str(r["name"]) ?? "",
      sector: str(r["sector"]) ?? "Other",
      industry: str(r["industry"]) ?? "",
      last: num(r["last"]),
      chgPct: num(r["chg_pct"]),
      chgVsIndexPct: num(r["chg_vs_index_pct"]),
      ytdPct: num(r["ytd_pct"]),
      volume: num(r["volume"]),
      relVolume: num(r["rel_volume"]),
      mcap: num(r["mcap"]),
      currency: str(r["currency"]),
    });
  }
  return { index: jStr(j["index"]) ?? "", refreshing: j["refreshing"] === true, source: sourceOf(j), indexChgPct: jNum(j["index_chg_pct"]), rows: out };
}

export interface BarSeries extends SourceStatus {
  readonly instrument: string;
  readonly interval: string | null;
  readonly last: number | null;
  /** Change base: the previous close for 1D, else the first bar's open. */
  readonly baseClose: number | null;
  /** Bar times (epoch ms) and closes, oldest first. */
  readonly ms: readonly number[];
  readonly close: readonly number[];
}

export interface GridBars {
  readonly range: string;
  readonly refreshing: boolean;
  readonly series: ReadonlyMap<string, BarSeries>;
}

/** Decodes `mkt.grid_bars`: the per-series status and their closes. */
export function decodeGridBars(buffer: ArrayBuffer): GridBars {
  const { rows, metadata } = decodeTable(buffer);
  const j = statusJson(metadata);
  const bars = new Map<string, { ms: number[]; close: number[] }>();
  for (const r of rows) {
    const id = str(r["instrument"]);
    const ns = num(r["ts_ns"]);
    const close = num(r["close"]);
    if (id === null || ns === null || close === null) continue;
    let s = bars.get(id);
    if (s === undefined) {
      s = { ms: [], close: [] };
      bars.set(id, s);
    }
    s.ms.push(ns / 1e6);
    s.close.push(close);
  }
  const series = new Map<string, BarSeries>();
  const list = Array.isArray(j["series"]) ? (j["series"] as unknown[]) : [];
  for (const raw of list) {
    if (typeof raw !== "object" || raw === null) continue;
    const s = raw as Json;
    const id = jStr(s["instrument"]);
    if (id === null) continue;
    const b = bars.get(id) ?? { ms: [], close: [] };
    const order = b.ms.map((_, i) => i).sort((x, y) => (b.ms[x] ?? 0) - (b.ms[y] ?? 0));
    series.set(id, {
      ...sourceOf(s),
      instrument: id,
      interval: jStr(s["interval"]),
      last: jNum(s["last"]),
      baseClose: jNum(s["base_close"]),
      ms: order.map((i) => b.ms[i] ?? 0),
      close: order.map((i) => b.close[i] ?? 0),
    });
  }
  return { range: jStr(j["range"]) ?? "", refreshing: j["refreshing"] === true, series };
}
