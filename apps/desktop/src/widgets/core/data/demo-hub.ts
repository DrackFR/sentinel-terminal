// DEMO adapter (SPEC-0008 §4.6, A3.5). Wraps the real DataHubClient: every call goes to the real
// hub first; a deterministic fixture is served only when the hub is the mock or rejects the input
// as unknown/unsupported. The C2 interval rejection is re-thrown unchanged (A3.5).
import type { ArrowQueryRequest, DataHubClient } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { encodeQuotes } from "./arrow";
import { demoDataset, demoOhlcv, demoQuote, demoSecurityFor, roundToTick } from "./fixtures";
import { gaussian, mulberry32, seedFor } from "./rng";
import type { FreshnessMeta } from "./types";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS, demoMeta } from "./types";

export { demoOhlcv };

const log = getLogger("widgets.core");

/** Demo live ticks: 2 Hz per subscribed topic. */
export const DEMO_TICK_MS = 500;

const QUOTE_TOPIC_PREFIX = "market:quote:";

export interface DemoHub extends DataHubClient {
  /** True once any input has been demo-served (never flips back). */
  readonly demoServed: boolean;
  /** Called with `true` the first time an input is demo-served. Returns an unsubscribe. */
  onDemoChange(cb: (served: boolean) => void): () => void;
  /**
   * True when `buffer` is a fixture this adapter returned from `queryArrowBatch`, false for a buffer
   * the wrapped hub returned. Lets a widget label the data it actually shows: `demoServed` never flips
   * back, so after a cold-start fallback it says nothing about a later real re-read.
   */
  isDemoBuffer(buffer: ArrayBuffer): boolean;
  /**
   * True once the wrapped hub showed it is the mock (§4.6 condition (a): a `subscribeTopic` frame
   * with `sourceProvider === 'mock'`, or a zero-length `queryArrowBatch` result). Never set by a
   * rejection (condition (b)). Never flips back.
   */
  readonly mockDetected: boolean;
  /** Called once when `mockDetected` becomes true. Returns an unsubscribe. */
  onMockDetected(cb: () => void): () => void;
  /** Hidden: demo tick timers stop. Visible again: they resume. */
  setVisible(visible: boolean): void;
  /** Stops every demo timer; later frames are dropped. */
  dispose(): void;
}

export interface DemoFallbackOptions {
  /** One deterministic snapshot at the demo instant and no timers. Default: `isDemoFrozen()`. */
  readonly frozen?: boolean;
  readonly now?: () => number;
  /** The display symbol of a FIGI, so demo quotes and bars follow the symbol's demo directory entry when the
   *  FIGI is a placeholder (the shell's mock path). Reference datasets carry `params.symbol` instead. */
  readonly symbolOf?: (figi: string) => string | undefined;
}

/** True when the URL query carries `demo=1` (SPEC-0020 demo workspace) or the test flag `freeze=1`. */
export function isDemoFrozen(search?: string): boolean {
  let s = search;
  if (s === undefined) {
    try {
      s = typeof location === "undefined" ? "" : location.search;
    } catch {
      s = "";
    }
  }
  const p = new URLSearchParams(s);
  return p.get("demo") === "1" || p.get("freeze") === "1";
}

/**
 * Demo mode for user state (§4.6: C4 state in memory, seeded, never persisted): the frozen demo
 * workspace (`demo=1` / `freeze=1`) or a mock DataHub (condition (a)). A real hub that rejects
 * with not_ready / invalid_topic (condition (b)) is NOT demo mode for user state: user lists,
 * drawings and templates still persist through C4 or the localStorage fallback (§4.1 C4).
 */
export function isDemoStateMode(hub: { readonly mockDetected: boolean }, frozen: boolean = isDemoFrozen()): boolean {
  return frozen || hub.mockDetected;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null;
}

function ipcKind(err: unknown): string | undefined {
  return isRecord(err) && typeof err.kind === "string" ? err.kind : undefined;
}

/** The A3.5 rejection: `{ kind: 'not_ready', detail: { component: 'fetch_ohlcv_arrow.interval' } }`. */
export function isIntervalRejection(err: unknown): boolean {
  return ipcKind(err) === "not_ready" && isRecord(err) && isRecord(err.detail) && err.detail.component === "fetch_ohlcv_arrow.interval";
}

/** §4.6 (b): invalid topic, not ready, or an unsupported query kind. */
export function isUnsupportedRejection(err: unknown): boolean {
  const kind = ipcKind(err);
  if (kind === "invalid_topic" || kind === "not_ready") return true;
  return err instanceof Error && err.message === "unknown arrow query kind";
}

function isC2Rejection(request: ArrowQueryRequest, err: unknown): boolean {
  return request.kind === "ohlcv" && request.interval !== undefined && request.interval !== "1d" && isIntervalRejection(err);
}

/** The fixture for a query, or null when the pack has none (the original outcome then stands). */
function demoForQuery(request: ArrowQueryRequest, symbolOf: (figi: string) => string | undefined): ArrayBuffer | null {
  switch (request.kind) {
    case "ohlcv":
    {
      const symbol = symbolOf(request.figi);
      return demoOhlcv(request.figi, request.interval ?? "1d", {
        startNs: request.startNs,
        endNs: request.endNs,
        mode: request.mode,
        ...(symbol !== undefined ? { symbol } : {}),
      });
    }
    case "dataset": {
      // A query without `params.symbol` takes the symbol this adapter knows for its key (symbolOf), so a
      // widget never sends a ticker for the demo's sake (the frozen C1 key is the FIGI).
      const known = request.params["symbol"] === undefined ? symbolOf(request.key) : undefined;
      const params = known !== undefined ? { ...request.params, symbol: known } : request.params;
      return demoDataset(request.dataset, request.key, params, request.asOfUtc);
    }
    default:
      return null;
  }
}

interface Sub {
  readonly topic: string;
  readonly figi: string | null;
  readonly cb: (buffer: ArrayBuffer, meta: FreshnessMeta) => void;
  demo: boolean;
  closed: boolean;
  timer: ReturnType<typeof setInterval> | undefined;
  last: number;
  extraVolume: number;
  rand: () => number;
}

function quoteFigi(topic: string): string | null {
  if (!topic.startsWith(QUOTE_TOPIC_PREFIX)) return null;
  const figi = topic.slice(QUOTE_TOPIC_PREFIX.length);
  return figi.length > 0 ? figi : null;
}

export function withDemoFallback(hub: DataHubClient, opts: DemoFallbackOptions = {}): DemoHub {
  const frozen = opts.frozen ?? isDemoFrozen();
  const now = opts.now ?? ((): number => Date.now());
  const symbolOf = opts.symbolOf ?? ((): string | undefined => undefined);
  const symOpt = (figi: string): { symbol?: string } => {
    const symbol = symbolOf(figi);
    return symbol !== undefined ? { symbol } : {};
  };
  const listeners = new Set<(served: boolean) => void>();
  const mockListeners = new Set<() => void>();
  const demoSubs = new Set<Sub>();
  const demoBuffers = new WeakSet<ArrayBuffer>();
  let served = false;
  let mock = false;
  let visible = true;
  let disposed = false;

  function markServed(what: string): void {
    if (served) return;
    served = true;
    log.info("demo data served", { input: what });
    for (const cb of [...listeners]) {
      try {
        cb(true);
      } catch {
        log.warn("demo change listener failed");
      }
    }
  }

  function markMock(): void {
    if (mock) return;
    mock = true;
    for (const cb of [...mockListeners]) {
      try {
        cb();
      } catch {
        log.warn("demo change listener failed");
      }
    }
  }

  function emit(sub: Sub, atMs: number, iso: string): void {
    if (sub.closed || disposed || sub.figi === null) return;
    const row = demoQuote(sub.figi, atMs, { last: sub.last, extraVolume: sub.extraVolume, ...symOpt(sub.figi) });
    sub.cb(encodeQuotes([row]), { ...demoMeta(), updatedAtUtc: iso });
  }

  function tick(sub: Sub): void {
    if (sub.figi === null) return;
    const sec = demoSecurityFor(sub.figi, symbolOf(sub.figi));
    const step = sub.last * 0.0008 * gaussian(sub.rand);
    sub.last = Math.max(sec.tick, roundToTick(sub.last + step, sec.tick));
    sub.extraVolume += Math.round(sub.rand() * 20) * 100;
    const t = now();
    emit(sub, t, new Date(t).toISOString());
  }

  function startTimer(sub: Sub): void {
    if (frozen || !visible || disposed || sub.closed || sub.timer !== undefined) return;
    sub.timer = setInterval(() => tick(sub), DEMO_TICK_MS);
  }

  function stopTimer(sub: Sub): void {
    if (sub.timer !== undefined) {
      clearInterval(sub.timer);
      sub.timer = undefined;
    }
  }

  function startDemo(sub: Sub): void {
    if (sub.demo || sub.closed || disposed || sub.figi === null) return;
    sub.demo = true;
    demoSubs.add(sub);
    sub.last = demoQuote(sub.figi, DEMO_INSTANT_MS, symOpt(sub.figi)).last;
    markServed(sub.topic);
    queueMicrotask(() => {
      if (frozen) {
        emit(sub, DEMO_INSTANT_MS, DEMO_INSTANT_ISO);
      } else {
        const t = now();
        emit(sub, t, new Date(t).toISOString());
        startTimer(sub);
      }
    });
  }

  return {
    get demoServed(): boolean {
      return served;
    },

    onDemoChange(cb) {
      listeners.add(cb);
      return () => {
        listeners.delete(cb);
      };
    },

    isDemoBuffer(buffer) {
      return demoBuffers.has(buffer);
    },

    get mockDetected(): boolean {
      return mock;
    },

    onMockDetected(cb) {
      mockListeners.add(cb);
      return () => {
        mockListeners.delete(cb);
      };
    },

    setVisible(next) {
      visible = next;
      for (const sub of demoSubs) {
        if (next) startTimer(sub);
        else stopTimer(sub);
      }
    },

    dispose() {
      disposed = true;
      for (const sub of demoSubs) stopTimer(sub);
      demoSubs.clear();
      listeners.clear();
      mockListeners.clear();
    },

    async subscribeTopic(topic, onArrowBatch) {
      const figi = quoteFigi(topic);
      const sub: Sub = {
        topic,
        figi,
        cb: onArrowBatch,
        demo: false,
        closed: false,
        timer: undefined,
        last: Number.NaN,
        extraVolume: 0,
        rand: mulberry32(seedFor("demo.tick", topic)),
      };
      const wrapped = (buffer: ArrayBuffer, meta: FreshnessMeta): void => {
        if (sub.closed || disposed || sub.demo) return;
        if (meta.sourceProvider === "mock") markMock();
        if (meta.sourceProvider === "mock" && figi !== null) {
          startDemo(sub);
          return;
        }
        onArrowBatch(buffer, meta);
      };
      let realUnsub: (() => Promise<void>) | undefined;
      try {
        realUnsub = await hub.subscribeTopic(topic, wrapped);
      } catch (err) {
        if (figi === null || !isUnsupportedRejection(err)) throw err;
        startDemo(sub);
      }
      return async () => {
        if (sub.closed) return;
        sub.closed = true;
        stopTimer(sub);
        demoSubs.delete(sub);
        if (realUnsub !== undefined) await realUnsub();
      };
    },

    async queryArrowBatch(request) {
      let buffer: ArrayBuffer;
      try {
        buffer = await hub.queryArrowBatch(request);
      } catch (err) {
        if (isC2Rejection(request, err) || !isUnsupportedRejection(err)) throw err;
        const demo = demoForQuery(request, symbolOf);
        if (demo === null) throw err;
        markServed(request.kind);
        demoBuffers.add(demo);
        return demo;
      }
      if (buffer.byteLength === 0) {
        markMock();
        const demo = demoForQuery(request, symbolOf);
        if (demo !== null) {
          markServed(request.kind);
          demoBuffers.add(demo);
          return demo;
        }
      }
      return buffer;
    },

    executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes> {
      return hub.executeControlCommand<TRes>(name, payload);
    },
  };
}
