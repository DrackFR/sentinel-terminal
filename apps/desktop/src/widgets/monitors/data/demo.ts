// DEMO adapter of the monitors pack (SPEC-0021 §4.2, the SPEC-0008 §4.6 rule). Every call goes to the
// real hub first; a deterministic fixture is served only when (a) the hub is the mock (a zero-length
// `queryArrowBatch` result) or (b) the hub rejects the input as `not_ready` / `invalid_topic`. A real
// host that answers is never replaced: rows it cannot fill stay empty with their reason.
import type { DataHubClient } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { encodeTable } from "./arrow";
import { demoDatasetB } from "./batch-b";
import { DATASET_BARS_SPARSE, DATASET_INDEX_SNAPSHOT } from "./datasets";
import { gaussian, mulberry32, seedFor } from "./rng";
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

function demoValues(id: string, level: number): DemoIndexValues {
  const rand = mulberry32(seedFor(DATASET_INDEX_SNAPSHOT, `${WEI_CASH}|${id}`));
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

/** `mkt.index_snapshot` fixture for `WEI.CASH`: every index live at the demo instant. */
export function demoIndexSnapshot(): ArrayBuffer {
  const rows = WEI_CASH_INDICES.map((ix) => ({ ix, v: demoValues(ix.id, ix.demoLevel) }));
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
    { name: "delay_min", type: "u32", values: col(() => 0) },
    { name: "known_at_ns", type: "ts_ns", values: col(() => DEMO_INSTANT_MS) },
    { name: "spark_interval", type: "utf8", values: col(() => "15m") },
    { name: "refreshing", type: "bool", values: col(() => false) },
  ]);
}

/** `mkt.bars_sparse` fixture for `WEI.CASH`: two sessions of 15-minute closes per index. */
export function demoBarsSparse(): ArrayBuffer {
  const times = demoSparkMs();
  const instrument: string[] = [];
  const ts: number[] = [];
  const close: number[] = [];
  for (const ix of WEI_CASH_INDICES) {
    const { spark } = demoValues(ix.id, ix.demoLevel);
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

/** The fixture for a dataset query, or null when the pack has none. */
export function demoDataset(dataset: string, key: string, params: Readonly<Record<string, string>> = {}): ArrayBuffer | null {
  if (key !== WEI_CASH) return demoDatasetB(dataset, key, params);
  if (dataset === DATASET_INDEX_SNAPSHOT) return demoIndexSnapshot();
  if (dataset === DATASET_BARS_SPARSE) return demoBarsSparse();
  return null;
}

export function withDemoFallback(hub: DataHubClient): MonitorsDemoHub {
  const demoBuffers = new WeakSet<ArrayBuffer>();
  let mock = false;
  const serve = (dataset: string, key: string, params: Readonly<Record<string, string>> = {}): ArrayBuffer | null => {
    const demo = demoDataset(dataset, key, params);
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
