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
