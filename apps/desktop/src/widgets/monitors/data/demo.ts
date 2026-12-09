// DEMO adapter of the monitors pack (SPEC-0021 §4.2, the SPEC-0008 §4.6 rule). Every call goes to the
// real hub first; a deterministic fixture is served only when (a) the hub is the mock (a zero-length
// `queryArrowBatch` result) or (b) the hub rejects the input as `not_ready` / `invalid_topic`. A real
// host that answers is never replaced: rows it cannot fill stay empty with their reason.
import type { DataHubClient } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { encodeTable } from "./arrow";
import { demoDatasetB } from "./batch-b";
import { DATASET_BARS_SPARSE, DATASET_GRID_BARS, DATASET_HEATMAP, DATASET_INDEX_SNAPSHOT, DATASET_MOVERS, STATUS_KEY } from "./datasets";
import { gaussian, mulberry32, seedFor } from "./rng";
import { GLCO_CONTRACTS, GLCO_DEFAULT } from "./universes/glco";
import { gridUniverse } from "./universes/grid";
import { WEI_CASH, WEI_CASH_INDICES } from "./universes/wei";

const log = getLogger("widgets.monitors");

/** The single UI 2.0 demo instant (SPEC-0020 §4.14): NY 10:45:01. */
export const DEMO_INSTANT_ISO = "2026-12-07T15:45:01Z";
export const DEMO_INSTANT_MS = Date.parse(DEMO_INSTANT_ISO);

export interface MonitorsDemoHub extends DataHubClient {
  /** True when `buffer` is a fixture this adapter returned (not the wrapped hub's). */
  isDemoBuffer(buffer: ArrayBuffer): boolean;
  /** True once the wrapped hub showed it is the mock (never flips back). */
  readonly mockDetected: boolean;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null;
}

/** §4.6 (b): invalid topic, not ready, or an unsupported query kind. */
export function isUnsupportedRejection(err: unknown): boolean {
  const kind = isRecord(err) && typeof err["kind"] === "string" ? err["kind"] : undefined;
  if (kind === "invalid_topic" || kind === "not_ready") return true;
  return err instanceof Error && err.message === "unknown arrow query kind";
}

const round2 = (v: number): number => Math.round(v * 100) / 100;

interface DemoIndexValues {
  readonly last: number;
  readonly prev: number;
  readonly high: number;
  readonly low: number;
  readonly ytdBase: number;
  readonly close5d: number;
  readonly close1m: number;
  readonly close3m: number;
  readonly close1y: number;
  readonly vol30d: number;
  readonly spark: readonly number[];
}

/** 15-minute bars per demo session (a 6.5 h session). */
const DEMO_BARS_PER_SESSION = 26;
const QUARTER_MS = 15 * 60_000;
const DAY_MS = 86_400_000;

function demoValues(id: string, level: number, universe = WEI_CASH): DemoIndexValues {
  const rand = mulberry32(seedFor(DATASET_INDEX_SNAPSHOT, `${universe}|${id}`));
  const pct = 0.006 * gaussian(rand);
  const last = round2(level);
  const prev = round2(level / (1 + pct));
  const back = (mean: number, sd: number): number => round2(level / (1 + mean + sd * gaussian(rand)));
  // A random walk from the session before's open to `last`, ending exactly on it.
  const n = DEMO_BARS_PER_SESSION * 2;
  const steps: number[] = [];
  let v = prev * (1 + 0.004 * gaussian(rand));
  for (let i = 0; i < n; i++) {
    v *= 1 + 0.0012 * gaussian(rand);
    steps.push(v);
  }
  const drift = last - (steps[n - 1] ?? last);
  const spark = steps.map((s, i) => round2(s + (drift * (i + 1)) / n));
  const hi = Math.max(last, prev, ...spark.slice(DEMO_BARS_PER_SESSION));
  const lo = Math.min(last, prev, ...spark.slice(DEMO_BARS_PER_SESSION));
  return {
    last,
    prev,
    high: round2(hi),
    low: round2(lo),
    ytdBase: back(0.15, 0.08),
    close5d: back(0.004, 0.015),
    close1m: back(0.012, 0.03),
    close3m: back(0.04, 0.05),
    close1y: back(0.18, 0.09),
    vol30d: Math.round((0.11 + 0.08 * rand()) * 10_000) / 10_000,
    spark,
  };
}

/** Demo bar times: two sessions of 15-minute bars, the last one ending at the demo instant. */
function demoSparkMs(): number[] {
  const out: number[] = [];
  const end = DEMO_INSTANT_MS - (DEMO_INSTANT_MS % QUARTER_MS);
  for (let s = 1; s >= 0; s--) {
    const sessionEnd = end - s * DAY_MS;
    for (let i = DEMO_BARS_PER_SESSION - 1; i >= 0; i--) out.push(sessionEnd - i * QUARTER_MS);
  }
  return out;
}

/** `mkt.index_snapshot` fixture of a universe (`WEI.CASH` or `GLCO.DEFAULT`): every row live at the demo instant. */
export function demoIndexSnapshot(universe = WEI_CASH): ArrayBuffer {
  const members = universe === GLCO_DEFAULT ? GLCO_CONTRACTS : WEI_CASH_INDICES;
  const rows = members.map((ix) => ({ ix, v: demoValues(ix.id, ix.demoLevel, universe) }));
  const col = <T>(f: (r: (typeof rows)[number]) => T): T[] => rows.map(f);
  return encodeTable([
    { name: "instrument", type: "utf8", values: col((r) => r.ix.id) },
    { name: "source", type: "utf8", values: col(() => "demo") },
    { name: "use_class", type: "utf8", values: col(() => "demo") },
    { name: "state", type: "utf8", values: col(() => "live") },
    { name: "reason", type: "utf8", values: col(() => null) },
    { name: "last", type: "f64", values: col((r) => r.v.last) },
    { name: "last_ns", type: "ts_ns", values: col(() => DEMO_INSTANT_MS) },
    { name: "session_date", type: "utf8", values: col(() => DEMO_INSTANT_ISO.slice(0, 10)) },
    { name: "prev_close", type: "f64", values: col((r) => r.v.prev) },
    { name: "open", type: "f64", values: col((r) => r.v.prev) },
    { name: "day_high", type: "f64", values: col((r) => r.v.high) },
    { name: "day_low", type: "f64", values: col((r) => r.v.low) },
    { name: "ytd_base", type: "f64", values: col((r) => r.v.ytdBase) },
    { name: "close_5d", type: "f64", values: col((r) => r.v.close5d) },
    { name: "close_1m", type: "f64", values: col((r) => r.v.close1m) },
    { name: "close_3m", type: "f64", values: col((r) => r.v.close3m) },
    { name: "close_1y", type: "f64", values: col((r) => r.v.close1y) },
    { name: "vol_30d", type: "f64", values: col((r) => r.v.vol30d) },
    { name: "ma_50", type: "f64", values: col((r) => round2((r.v.last + r.v.close1m + r.v.close3m) / 3)) },
    { name: "ma_200", type: "f64", values: col((r) => round2((r.v.close1m + r.v.close3m + r.v.close1y) / 3)) },
    { name: "delay_min", type: "u32", values: col(() => 0) },
    { name: "known_at_ns", type: "ts_ns", values: col(() => DEMO_INSTANT_MS) },
    { name: "spark_interval", type: "utf8", values: col(() => "15m") },
    { name: "refreshing", type: "bool", values: col(() => false) },
  ]);
}

/** `mkt.bars_sparse` fixture of a universe: two sessions of 15-minute closes per member. */
export function demoBarsSparse(universe = WEI_CASH): ArrayBuffer {
  const times = demoSparkMs();
  const instrument: string[] = [];
  const ts: number[] = [];
  const close: number[] = [];
  const members = universe === GLCO_DEFAULT ? GLCO_CONTRACTS : WEI_CASH_INDICES;
  for (const ix of members) {
    const { spark } = demoValues(ix.id, ix.demoLevel, universe);
    spark.forEach((c, i) => {
      instrument.push(ix.id);
      ts.push((times[i] ?? DEMO_INSTANT_MS) * 1e6);
      close.push(c);
    });
  }
  return encodeTable([
    { name: "instrument", type: "utf8", values: instrument },
    { name: "ts_ns", type: "i64", values: ts },
    { name: "close", type: "f64", values: close },
  ]);
}

const DEMO_STATUS = { state: "live", reason: null, source: "demo", personal_use: false, known_at: DEMO_INSTANT_ISO, delay_minutes: 0 };

const DEMO_SECTORS = [
  "Technology",
  "Financials",
  "Health Care",
  "Consumer Discretionary",
  "Communication Services",
  "Industrials",
  "Consumer Staples",
  "Energy",
  "Utilities",
  "Materials",
  "Real Estate",
] as const;

interface DemoMember {
  readonly symbol: string;
  readonly sector: string;
  readonly mcap: number;
  readonly last: number;
  readonly chg: number;
  readonly ytd: number;
  readonly volume: number;
}

/** Deterministic pseudo-members (`DEMO01`…): sectors, a power-law cap and a daily move. */
function demoMembers(key: string, count: number, prefix: string): DemoMember[] {
  const rand = mulberry32(seedFor(DATASET_HEATMAP, key));
  const out: DemoMember[] = [];
  for (let i = 0; i < count; i++) {
    const sector = DEMO_SECTORS[Math.floor(rand() * DEMO_SECTORS.length)] ?? "Technology";
    const mcap = Math.round(4e12 / Math.pow(i + 1, 1.1));
    const last = round2(20 + rand() * 480);
    out.push({
      symbol: `${prefix}${String(i + 1).padStart(2, "0")}`,
      sector,
      mcap,
      last,
      chg: round2(1.6 * gaussian(rand)),
      ytd: round2(12 + 18 * gaussian(rand)),
      volume: Math.round(5e5 + rand() * 4e7),
    });
  }
  return out;
}

/** `mkt.heatmap` fixture: 80 members (SPX/NDX/DJI) or 40 (IBOV). */
export function demoHeatmap(key: string): ArrayBuffer {
  const ibov = key === "IDX.IBOV";
  const members = demoMembers(key, ibov ? 40 : 80, "DEMO");
  const indexChg = round2(members.reduce((a, m) => a + m.chg * m.mcap, 0) / members.reduce((a, m) => a + m.mcap, 0));
  const col = <T>(f: (m: DemoMember) => T): T[] => members.map(f);
  return encodeTable(
    [
      { name: "instrument", type: "utf8", values: col((m) => `demo:${m.symbol}`) },
      { name: "symbol", type: "utf8", values: col((m) => m.symbol) },
      { name: "name", type: "utf8", values: col((m) => `Demo company ${m.symbol.slice(4)}`) },
      { name: "sector", type: "utf8", values: col((m) => m.sector) },
      { name: "industry", type: "utf8", values: col(() => "Demo industry") },
      { name: "last", type: "f64", values: col((m) => m.last) },
      { name: "chg_pct", type: "f64", values: col((m) => m.chg) },
      { name: "chg_vs_index_pct", type: "f64", values: col((m) => round2(m.chg - indexChg)) },
      { name: "ytd_pct", type: "f64", values: col((m) => m.ytd) },
      { name: "volume", type: "f64", values: col((m) => m.volume) },
      { name: "rel_volume", type: "f64", values: col(() => 1) },
      { name: "mcap", type: "f64", values: col((m) => m.mcap) },
      { name: "currency", type: "utf8", values: col(() => (ibov ? "BRL" : "USD")) },
    ],
    { [STATUS_KEY]: JSON.stringify({ ...DEMO_STATUS, index: key.slice(4), refreshing: false, index_chg_pct: indexChg }) },
  );
}

/** `mkt.movers` fixture: top `n` gainers, losers and most active of 60 demo equities. */
export function demoMovers(key: string, params: Readonly<Record<string, string>>): ArrayBuffer {
  const market = params["market"] ?? "US";
  const window = params["window"] ?? "1D";
  const n = Math.max(1, Math.min(50, Number(params["n"] ?? "5") || 5));
  const members = demoMembers(`${key}|${market}|${window}`, 60, "DEMO");
  const scale = window === "1D" ? 1 : window === "5D" ? 2.2 : window === "1M" ? 4.5 : 9;
  const ranked = members.map((m) => ({ m, c: round2(m.chg * scale), tv: m.volume * m.last }));
  const sorted = (f: (a: (typeof ranked)[number], b: (typeof ranked)[number]) => number): typeof ranked => [...ranked].sort(f).slice(0, n);
  const lists: [string, typeof ranked][] = [
    ["gainers", sorted((a, b) => b.c - a.c).filter((r) => r.c > 0)],
    ["losers", sorted((a, b) => a.c - b.c).filter((r) => r.c < 0)],
    ["active", sorted((a, b) => b.tv - a.tv)],
  ];
  const rows = lists.flatMap(([direction, list]) => list.map((r, i) => ({ direction, rank: i + 1, ...r })));
  const col = <T>(f: (r: (typeof rows)[number]) => T): T[] => rows.map(f);
  return encodeTable(
    [
      { name: "instrument", type: "utf8", values: col((r) => `demo:${r.m.symbol}`) },
      { name: "symbol", type: "utf8", values: col((r) => r.m.symbol) },
      { name: "name", type: "utf8", values: col((r) => `Demo company ${r.m.symbol.slice(4)}`) },
      { name: "asset_class", type: "utf8", values: col(() => "equity") },
      { name: "last", type: "f64", values: col((r) => r.m.last) },
      { name: "chg_pct", type: "f64", values: col((r) => r.c) },
      { name: "rank", type: "u32", values: col((r) => r.rank) },
      { name: "direction", type: "utf8", values: col((r) => r.direction) },
      { name: "net", type: "f64", values: col((r) => round2(r.m.last - r.m.last / (1 + r.c / 100))) },
      { name: "volume", type: "f64", values: col((r) => r.m.volume) },
      { name: "traded_value", type: "f64", values: col((r) => Math.round(r.tv)) },
      { name: "mcap_usd", type: "f64", values: col((r) => r.m.mcap) },
      { name: "currency", type: "utf8", values: col(() => "USD") },
      { name: "sector", type: "utf8", values: col((r) => r.m.sector) },
    ],
    {
      [STATUS_KEY]: JSON.stringify({
        market,
        window,
        refreshing: false,
        classes: [{ ...DEMO_STATUS, asset_class: "equity", universe_size: members.length }],
      }),
    },
  );
}

/** Bars per demo range (the host's intervals: 5m, 15m, 60m, 1d, 1wk). */
const DEMO_RANGE_BARS: Readonly<Record<string, { readonly n: number; readonly stepMs: number; readonly interval: string }>> = {
  "1D": { n: 78, stepMs: 5 * 60_000, interval: "5m" },
  "5D": { n: 130, stepMs: 15 * 60_000, interval: "15m" },
  "1M": { n: 154, stepMs: 60 * 60_000, interval: "60m" },
  "3M": { n: 63, stepMs: DAY_MS, interval: "1d" },
  "6M": { n: 126, stepMs: DAY_MS, interval: "1d" },
  YTD: { n: 236, stepMs: DAY_MS, interval: "1d" },
  "1Y": { n: 252, stepMs: DAY_MS, interval: "1d" },
  "5Y": { n: 260, stepMs: 7 * DAY_MS, interval: "1wk" },
};

/** `mkt.grid_bars` fixture: a seeded walk per requested id (`ids` param), on the range's interval. */
export function demoGridBars(key: string, params: Readonly<Record<string, string>>): ArrayBuffer {
  const range = params["range"] ?? "1D";
  const spec = DEMO_RANGE_BARS[range] ?? { n: 78, stepMs: 5 * 60_000, interval: "5m" };
  const known = new Set(gridUniverse(key).items.map((i) => i.id));
  const ids = (params["ids"] ?? "").split(",").filter((id) => id !== "");
  const instrument: string[] = [];
  const ts: number[] = [];
  const o: number[] = [];
  const hi: number[] = [];
  const lo: number[] = [];
  const cl: number[] = [];
  const series = ids.map((id) => {
    if (!known.has(id)) return { ...DEMO_STATUS, state: "unavailable", reason: "UNKNOWN_INSTRUMENT", source: null, instrument: id, interval: null, last: null, base_close: null, bars: 0 };
    const rand = mulberry32(seedFor(DATASET_GRID_BARS, `${id}|${range}`));
    let v = 100 * (1 + 0.2 * gaussian(rand));
    const first = v;
    for (let i = 0; i < spec.n; i++) {
      const open = v;
      v *= 1 + 0.004 * gaussian(rand);
      instrument.push(id);
      ts.push((DEMO_INSTANT_MS - (spec.n - 1 - i) * spec.stepMs) * 1e6);
      o.push(round2(open));
      hi.push(round2(Math.max(open, v) * 1.001));
      lo.push(round2(Math.min(open, v) * 0.999));
      cl.push(round2(v));
    }
    return { ...DEMO_STATUS, instrument: id, interval: spec.interval, last: round2(v), base_close: round2(first), bars: spec.n };
  });
  return encodeTable(
    [
      { name: "instrument", type: "utf8", values: instrument },
      { name: "ts_ns", type: "i64", values: ts },
      { name: "open", type: "f64", values: o },
      { name: "high", type: "f64", values: hi },
      { name: "low", type: "f64", values: lo },
      { name: "close", type: "f64", values: cl },
    ],
    { [STATUS_KEY]: JSON.stringify({ range, refreshing: false, series }) },
  );
}

/** The fixture for a dataset query, or null when the pack has none. */
export function demoDataset(dataset: string, key: string, params: Readonly<Record<string, string>> = {}): ArrayBuffer | null {
  if (key === WEI_CASH || key === GLCO_DEFAULT) {
    if (dataset === DATASET_INDEX_SNAPSHOT) return demoIndexSnapshot(key);
    if (dataset === DATASET_BARS_SPARSE) return demoBarsSparse(key);
    return null;
  }
  if (dataset === DATASET_MOVERS && key.startsWith("MOST.")) return demoMovers(key, params);
  if (dataset === DATASET_HEATMAP && key.startsWith("IDX.")) return demoHeatmap(key);
  if (dataset === DATASET_GRID_BARS && key.startsWith("GRID.")) return demoGridBars(key, params);
  return demoDatasetB(dataset, key, params);
}

export function withDemoFallback(hub: DataHubClient): MonitorsDemoHub {
  const demoBuffers = new WeakSet<ArrayBuffer>();
  let mock = false;
  const serve = (dataset: string, key: string, params: Readonly<Record<string, string>> | undefined): ArrayBuffer | null => {
    const demo = demoDataset(dataset, key, params ?? {});
    if (demo !== null) {
      demoBuffers.add(demo);
      log.info("demo data served", { dataset });
    }
    return demo;
  };
  return {
    get mockDetected(): boolean {
      return mock;
    },
    isDemoBuffer(buffer) {
      return demoBuffers.has(buffer);
    },
    subscribeTopic(topic, cb) {
      return hub.subscribeTopic(topic, cb);
    },
    executeControlCommand(name, payload) {
      return hub.executeControlCommand(name, payload);
    },
    async queryArrowBatch(request) {
      let buffer: ArrayBuffer;
      try {
        buffer = await hub.queryArrowBatch(request);
      } catch (err) {
        if (request.kind !== "dataset" || !isUnsupportedRejection(err)) throw err;
        const demo = serve(request.dataset, request.key, request.params);
        if (demo === null) throw err;
        return demo;
      }
      if (buffer.byteLength === 0) {
        mock = true;
        if (request.kind === "dataset") return serve(request.dataset, request.key, request.params) ?? buffer;
      }
      return buffer;
    },
  };
}
