import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, OhlcvArrowQuery } from "../../../registry/contracts";
import { decodeLatestQuote, decodeOhlcv, decodeQuoteRows, encodeRows } from "../data/arrow";
import { DATASET_SCHEMAS, decodeEps, decodeProfile, queryDataset } from "../data/datasets";
import { DEMO_TICK_MS, demoOhlcv, isDemoFrozen, isDemoStateMode, isIntervalRejection, withDemoFallback } from "../data/demo-hub";
import { DEMO_QM_LIST, demoSecurityBySymbol } from "../data/demo-securities";
import { demoDataset } from "../data/fixtures";
import type { FreshnessMeta } from "../data/types";
import { DEMO_ENTITLEMENT_NOTE, DEMO_INSTANT_ISO, DEMO_INSTANT_MS } from "../data/types";

type Frame = { buffer: ArrayBuffer; meta: FreshnessMeta };

const NVDA = demoSecurityBySymbol("NVDA");
if (NVDA === undefined) throw new Error("NVDA missing from the demo directory");
const FIGI = NVDA.figi;
const AS_OF = DEMO_INSTANT_ISO;

async function flush(): Promise<void> {
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

/** Mirrors registry/mock-datahub.ts (not imported: packs import only registry/contracts). */
function mockHub(): DataHubClient & { unsubs: number } {
  const hub = {
    unsubs: 0,
    subscribeTopic(_topic: string, onArrowBatch: (b: ArrayBuffer, m: FreshnessMeta) => void) {
      queueMicrotask(() => onArrowBatch(new ArrayBuffer(0), { code: "A", sourceProvider: "mock", updatedAtUtc: new Date(0).toISOString() }));
      return Promise.resolve(() => {
        hub.unsubs++;
        return Promise.resolve();
      });
    },
    queryArrowBatch(_r: ArrowQueryRequest) {
      return Promise.resolve(new ArrayBuffer(0));
    },
    executeControlCommand<T>(name: string, _p: unknown): Promise<T> {
      return Promise.reject<T>(new Error(`mock DataHub: control command ${name} not implemented`));
    },
  };
  return hub;
}

const INTERVAL_REJECTION = { kind: "not_ready", detail: { component: "fetch_ohlcv_arrow.interval" } } as const;

function ohlcv(interval?: OhlcvArrowQuery["interval"]): OhlcvArrowQuery {
  return { kind: "ohlcv", figi: FIGI, startNs: 0n, endNs: BigInt(DEMO_INSTANT_MS) * 1_000_000n, mode: "SplitAdjusted", asOfUtc: AS_OF, ...(interval === undefined ? {} : { interval }) };
}

/** A fake real hub: serves ref.profile, rejects every other dataset as `not_ready fetch_dataset_arrow`. */
function fakeRealHub(served: ArrayBuffer, ohlcvReject?: unknown): DataHubClient {
  return {
    subscribeTopic: () => Promise.resolve(() => Promise.resolve()),
    queryArrowBatch(r) {
      if (r.kind === "dataset") {
        if (r.dataset === "ref.profile") return Promise.resolve(served);
        return Promise.reject({ kind: "not_ready", detail: { component: "fetch_dataset_arrow" } });
      }
      if (r.kind === "ohlcv" && ohlcvReject !== undefined) return Promise.reject(ohlcvReject);
      return Promise.resolve(served);
    },
    executeControlCommand: <T>() => Promise.resolve(undefined as T),
  };
}

const realProfile = encodeRows(DATASET_SCHEMAS["ref.profile"], [
  { figi: FIGI, name: "Real row", asset_class: "EQ", source: "sec_edgar", known_at_utc: "2026-12-01T00:00:00Z" },
]);

describe("withDemoFallback: §4.6 serving conditions", () => {
  it("passes a served dataset through untouched and demo-serves a not_ready one", async () => {
    const hub = withDemoFallback(fakeRealHub(realProfile), { frozen: true });
    const changes: boolean[] = [];
    hub.onDemoChange((s) => changes.push(s));

    const profile = await queryDataset(hub, "ref.profile", FIGI, {}, AS_OF);
    expect(profile).toBe(realProfile);
    expect(decodeProfile(profile)?.name).toBe("Real row");
    expect(hub.demoServed).toBe(false);
    expect(changes).toEqual([]);

    const eps = await queryDataset(hub, "est.eps", FIGI, {}, AS_OF);
    expect(eps.byteLength).toBeGreaterThan(0);
    expect(decodeEps(eps)).toHaveLength(3);
    expect(hub.demoServed).toBe(true);
    expect(changes).toEqual([true]);

    await queryDataset(hub, "est.ratings", FIGI, {}, AS_OF);
    expect(changes).toEqual([true]); // fires once
  });

  it("demo-serves every core input of the mock hub (0-byte buffers and mock frames)", async () => {
    const hub = withDemoFallback(mockHub(), { frozen: true });
    const bars = decodeOhlcv(await hub.queryArrowBatch(ohlcv()));
    expect(bars.length).toBeGreaterThan(9000);
    for (const ds of ["ref.profile", "ref.snapshot", "est.eps", "est.ratings"]) {
      const buf = await queryDataset(hub, ds, FIGI, {}, AS_OF);
      expect(new Uint8Array(buf)).toEqual(new Uint8Array(demoDataset(ds, FIGI, {}, AS_OF) ?? new ArrayBuffer(0)));
    }
    const frames: Frame[] = [];
    await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => frames.push({ buffer, meta }));
    await flush();
    expect(frames).toHaveLength(1);
    expect(hub.demoServed).toBe(true);
  });

  it("passes a non-core dataset and a macro query of the mock through (no fixture)", async () => {
    const hub = withDemoFallback(mockHub(), { frozen: true });
    const buf = await queryDataset(hub, "universe.members", "WEI.CASH", {}, AS_OF);
    expect(buf.byteLength).toBe(0);
    const macro = await hub.queryArrowBatch({ kind: "macro_pit", seriesId: "x", asOfUtc: AS_OF, includePreliminary: false });
    expect(macro.byteLength).toBe(0);
    expect(hub.demoServed).toBe(false);
  });

  it("re-throws the A3.5 C2 interval rejection unchanged and serves no demo bars ('5m')", async () => {
    const real = fakeRealHub(realProfile, INTERVAL_REJECTION);
    const spy = vi.spyOn(real, "queryArrowBatch");
    const hub = withDemoFallback(real, { frozen: true });
    let caught: unknown;
    try {
      await hub.queryArrowBatch(ohlcv("5m"));
    } catch (err) {
      caught = err;
    }
    expect(caught).toBe(INTERVAL_REJECTION);
    expect(isIntervalRejection(caught)).toBe(true);
    expect(hub.demoServed).toBe(false);
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it("falls back to demo for a not_ready with any other component", async () => {
    for (const component of ["fetch_ohlcv_arrow", "storage", "fetch_dataset_arrow"]) {
      const err = { kind: "not_ready", detail: { component } };
      const hub = withDemoFallback(fakeRealHub(realProfile, err), { frozen: true });
      const buf = await hub.queryArrowBatch(ohlcv("5m"));
      expect(new Uint8Array(buf)).toEqual(new Uint8Array(demoOhlcv(FIGI, "5m", { startNs: 0n, endNs: BigInt(DEMO_INSTANT_MS) * 1_000_000n, mode: "SplitAdjusted" })));
      expect(hub.demoServed).toBe(true);
    }
    // The interval rejection on a daily query is just a not_ready: demo.
    const hub = withDemoFallback(fakeRealHub(realProfile, INTERVAL_REJECTION), { frozen: true });
    expect((await hub.queryArrowBatch(ohlcv())).byteLength).toBeGreaterThan(0);
  });

  it("re-throws adjustment_unavailable and other rejections unchanged", async () => {
    for (const err of [{ kind: "adjustment_unavailable" }, { kind: "storage", detail: { code: "Io" } }, new Error("boom")]) {
      const hub = withDemoFallback(fakeRealHub(realProfile, err), { frozen: true });
      await expect(hub.queryArrowBatch(ohlcv())).rejects.toBe(err);
      expect(hub.demoServed).toBe(false);
    }
  });

  it("demo-serves an unsupported query kind (plain Error 'unknown arrow query kind')", async () => {
    const err = new Error("unknown arrow query kind");
    const real: DataHubClient = { ...mockHub(), queryArrowBatch: () => Promise.reject(err) };
    const hub = withDemoFallback(real, { frozen: true });
    expect(decodeProfile(await queryDataset(hub, "ref.profile", FIGI, {}, AS_OF))?.name).toBe("NVIDIA Corp.");
    // No fixture for the kind: the original rejection stands.
    await expect(hub.queryArrowBatch({ kind: "squant_op", op: "x", payloadJson: "{}" })).rejects.toBe(err);
  });

  it("forwards control commands to the real hub", async () => {
    const hub = withDemoFallback(mockHub(), { frozen: true });
    await expect(hub.executeControlCommand("x", {})).rejects.toThrow("control command x");
  });
});

describe("withDemoFallback: determinism and demo frames", () => {
  it("same seed => byte-identical Arrow buffers", async () => {
    for (const iv of ["1m", "5m", "1h", "4h", "1d", "1w", "1mo"] as const) {
      expect(new Uint8Array(demoOhlcv(FIGI, iv))).toEqual(new Uint8Array(demoOhlcv(FIGI, iv)));
    }
    const a = await withDemoFallback(mockHub(), { frozen: true }).queryArrowBatch(ohlcv());
    const b = await withDemoFallback(mockHub(), { frozen: true }).queryArrowBatch(ohlcv());
    expect(a).not.toBe(b);
    expect(new Uint8Array(a)).toEqual(new Uint8Array(b));
    const key = DEMO_QM_LIST.map((x) => x.figi).sort().join(",");
    expect(new Uint8Array(demoDataset("mkt.session_ref", key) ?? new ArrayBuffer(1))).toEqual(new Uint8Array(demoDataset("mkt.session_ref", key) ?? new ArrayBuffer(2)));
  });

  it("frozen demo frames are deterministic and report sourceProvider 'demo'", async () => {
    const run = async (): Promise<Frame[]> => {
      const hub = withDemoFallback(mockHub(), { frozen: true });
      const frames: Frame[] = [];
      await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => frames.push({ buffer, meta }));
      await flush();
      return frames;
    };
    const [x, y] = [await run(), await run()];
    expect(x).toHaveLength(1);
    const f = x[0];
    if (f === undefined) throw new Error("no frame");
    expect(f.meta).toEqual({ code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_ENTITLEMENT_NOTE });
    expect(new Uint8Array(f.buffer)).toEqual(new Uint8Array(y[0]?.buffer ?? new ArrayBuffer(0)));
    const rows = decodeQuoteRows(f.buffer);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ figi: FIGI, tsNs: DEMO_INSTANT_MS * 1_000_000, last: NVDA.basePrice });
    const q = rows[0];
    if (q === undefined) throw new Error("no row");
    expect(q.bid).toBeLessThan(q.last);
    expect(q.ask).toBeGreaterThan(q.last);
    expect(q.bidSize).toBeGreaterThan(0);
    expect(q.volume).toBeGreaterThan(0);
  });

  it("real frames from a non-mock hub pass through untouched (same ArrayBuffer)", async () => {
    const frame = new ArrayBuffer(16);
    const meta: FreshnessMeta = { code: "L", sourceProvider: "finnhub", updatedAtUtc: AS_OF };
    let unsubbed = 0;
    const real: DataHubClient = {
      ...mockHub(),
      subscribeTopic(_t, cb) {
        queueMicrotask(() => cb(frame, meta));
        return Promise.resolve(() => {
          unsubbed++;
          return Promise.resolve();
        });
      },
    };
    const hub = withDemoFallback(real, { frozen: false });
    const got: Frame[] = [];
    const unsub = await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, m) => got.push({ buffer, meta: m }));
    await flush();
    expect(got).toHaveLength(1);
    expect(got[0]?.buffer).toBe(frame);
    expect(got[0]?.meta).toBe(meta);
    expect(hub.demoServed).toBe(false);
    await unsub();
    expect(unsubbed).toBe(1);
  });

  it("demo-serves a quote topic the real hub rejects as invalid_topic or not_ready", async () => {
    for (const err of [{ kind: "invalid_topic", detail: { topic: "x" } }, { kind: "not_ready", detail: { component: "datahub" } }]) {
      const real: DataHubClient = { ...mockHub(), subscribeTopic: () => Promise.reject(err) };
      const hub = withDemoFallback(real, { frozen: true });
      const got: Frame[] = [];
      const unsub = await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => got.push({ buffer, meta }));
      await flush();
      expect(got.map((g) => g.meta.sourceProvider)).toEqual(["demo"]);
      await unsub();
    }
    // A non-quote topic has no fixture: the rejection stands.
    const err = { kind: "invalid_topic", detail: { topic: "news:stream:x" } };
    const hub = withDemoFallback({ ...mockHub(), subscribeTopic: () => Promise.reject(err) }, { frozen: true });
    await expect(hub.subscribeTopic("news:stream:x", () => undefined)).rejects.toBe(err);
  });
});

describe("mockDetected / isDemoStateMode (demo mode for user state = frozen or condition (a) only)", () => {
  it("a mock frame or a zero-length query sets mockDetected once and notifies; isDemoStateMode follows", async () => {
    for (const via of ["frame", "query"] as const) {
      const hub = withDemoFallback(mockHub(), { frozen: false });
      const seen: number[] = [];
      hub.onMockDetected(() => seen.push(1));
      expect(hub.mockDetected).toBe(false);
      expect(isDemoStateMode(hub, false)).toBe(false);
      if (via === "frame") {
        const unsub = await hub.subscribeTopic("news:stream:x", () => undefined); // no fixture: still the mock
        await flush();
        await unsub();
      } else {
        await queryDataset(hub, "macro.unknown", "x", {}, AS_OF); // no fixture: still the mock
      }
      expect(hub.mockDetected).toBe(true);
      await queryDataset(hub, "ref.profile", FIGI, {}, AS_OF);
      expect(seen).toEqual([1]);
      expect(isDemoStateMode(hub, false)).toBe(true);
      hub.dispose();
    }
  });

  it("a real hub rejecting with not_ready / invalid_topic (condition (b)) is demo-served but NOT demo mode for user state", async () => {
    const real: DataHubClient = { ...fakeRealHub(realProfile), subscribeTopic: () => Promise.reject({ kind: "not_ready", detail: { component: "datahub" } }) };
    const hub = withDemoFallback(real, { frozen: false });
    await queryDataset(hub, "est.eps", FIGI, {}, AS_OF);
    const unsub = await hub.subscribeTopic(`market:quote:${FIGI}`, () => undefined);
    await flush();
    expect(hub.demoServed).toBe(true);
    expect(hub.mockDetected).toBe(false);
    expect(isDemoStateMode(hub, false)).toBe(false);
    expect(isDemoStateMode(hub, true)).toBe(true); // the frozen demo workspace always is
    await unsub();
    hub.dispose();
  });
});

describe("withDemoFallback: ticks, visibility, freeze", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("isDemoFrozen reads demo=1 / freeze=1", () => {
    expect(isDemoFrozen("?demo=1")).toBe(true);
    expect(isDemoFrozen("?freeze=1")).toBe(true);
    expect(isDemoFrozen("?a=2&freeze=1")).toBe(true);
    expect(isDemoFrozen("?demo=0")).toBe(false);
    expect(isDemoFrozen("")).toBe(false);
    expect(typeof isDemoFrozen()).toBe("boolean");
  });

  for (const search of ["?demo=1", "?freeze=1"]) {
    it(`frozen (${search}) delivers exactly one snapshot and starts no timer`, async () => {
      const hub = withDemoFallback(mockHub(), { frozen: isDemoFrozen(search) });
      const got: Frame[] = [];
      await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => got.push({ buffer, meta }));
      await flush();
      expect(vi.getTimerCount()).toBe(0);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(got).toHaveLength(1);
      expect(vi.getTimerCount()).toBe(0);
    });
  }

  it("ticks at 2 Hz per topic; setVisible(false) stops them, setVisible(true) resumes", async () => {
    let t = DEMO_INSTANT_MS;
    const hub = withDemoFallback(mockHub(), { frozen: false, now: () => t });
    const a: Frame[] = [];
    const b: Frame[] = [];
    await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => a.push({ buffer, meta }));
    const other = DEMO_QM_LIST[1]?.figi ?? "";
    await hub.subscribeTopic(`market:quote:${other}`, (buffer, meta) => b.push({ buffer, meta }));
    await flush();
    expect(a).toHaveLength(1); // initial snapshot
    expect(vi.getTimerCount()).toBe(2);
    t += 2000;
    await vi.advanceTimersByTimeAsync(2000);
    expect(a).toHaveLength(1 + 2000 / DEMO_TICK_MS);
    expect(b).toHaveLength(1 + 2000 / DEMO_TICK_MS);
    for (const f of a) expect(f.meta.sourceProvider).toBe("demo");
    const lasts = a.map((f) => decodeLatestQuote(f.buffer)?.last ?? Number.NaN);
    expect(lasts.every((x) => Number.isFinite(x) && Math.abs(x / NVDA.basePrice - 1) < 0.05)).toBe(true);

    hub.setVisible(false);
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(5000);
    expect(a).toHaveLength(5);

    hub.setVisible(true);
    expect(vi.getTimerCount()).toBe(2);
    await vi.advanceTimersByTimeAsync(1000);
    expect(a).toHaveLength(7);
    hub.dispose();
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(5000);
    expect(a).toHaveLength(7);
  });

  it("the tick walk is seeded: two adapters produce identical frames", async () => {
    const run = async (): Promise<number[]> => {
      const hub = withDemoFallback(mockHub(), { frozen: false, now: () => DEMO_INSTANT_MS });
      const got: number[] = [];
      await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer) => got.push(decodeLatestQuote(buffer)?.last ?? Number.NaN));
      await flush();
      await vi.advanceTimersByTimeAsync(3000);
      hub.dispose();
      return got;
    };
    const x = await run();
    expect(x).toHaveLength(7);
    expect(await run()).toEqual(x);
  });

  it("unsubscribe stops that topic's timer and forwards to the real unsubscribe", async () => {
    const real = mockHub();
    const hub = withDemoFallback(real, { frozen: false });
    const got: Frame[] = [];
    const unsub = await hub.subscribeTopic(`market:quote:${FIGI}`, (buffer, meta) => got.push({ buffer, meta }));
    const keep = await hub.subscribeTopic(`market:quote:${DEMO_QM_LIST[2]?.figi ?? ""}`, () => undefined);
    await flush();
    expect(vi.getTimerCount()).toBe(2);
    await unsub();
    expect(real.unsubs).toBe(1);
    expect(vi.getTimerCount()).toBe(1);
    const n = got.length;
    await vi.advanceTimersByTimeAsync(2000);
    expect(got).toHaveLength(n);
    await unsub(); // idempotent
    expect(real.unsubs).toBe(1);
    await keep();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("symbolOf (placeholder FIGIs on the shell's mock path)", () => {
  it("prices demo bars and quotes from the symbol's directory entry", async () => {
    const placeholder = "DMGPLACEHOLD0";
    const nvda = demoSecurityBySymbol("NVDA");
    expect(nvda).toBeDefined();
    const plain = withDemoFallback(mockHub(), { frozen: true });
    const bySym = withDemoFallback(mockHub(), { frozen: true, symbolOf: (f) => (f === placeholder ? "NVDA" : undefined) });
    const q: OhlcvArrowQuery = { kind: "ohlcv", figi: placeholder, startNs: 0n, endNs: BigInt(DEMO_INSTANT_MS) * 1_000_000n, mode: "SplitAdjusted", asOfUtc: DEMO_INSTANT_ISO };
    const a = decodeOhlcv(await plain.queryArrowBatch(q));
    const b = decodeOhlcv(await bySym.queryArrowBatch(q));
    const expected = decodeOhlcv(demoOhlcv(placeholder, "1d", { symbol: "NVDA", startNs: q.startNs, endNs: q.endNs, mode: q.mode }));
    expect(Array.from(b.close)).toEqual(Array.from(expected.close));
    expect(Array.from(a.close)).not.toEqual(Array.from(b.close));
    const quotes: number[] = [];
    await bySym.subscribeTopic(`market:quote:${placeholder}`, (buf) => {
      for (const r of decodeQuoteRows(buf)) quotes.push(r.last);
    });
    await new Promise((r) => setTimeout(r, 0));
    expect(quotes[0]).toBe(expected.close[expected.close.length - 1]);
    plain.dispose();
    bySym.dispose();
  });
});

describe("dataset queries without params.symbol (review round 2)", () => {
  it("take the symbol the adapter maps for the key, so a widget never sends a ticker for the demo", async () => {
    const placeholder = "BBGPLACEHOLD";
    const hub = withDemoFallback(mockHub(), { frozen: true, symbolOf: (f) => (f === placeholder ? "NVDA" : undefined) });
    const buf = await hub.queryArrowBatch({ kind: "dataset", dataset: "ref.profile", key: placeholder, params: {}, asOfUtc: DEMO_INSTANT_ISO });
    expect(decodeProfile(buf)?.name).toBe("NVIDIA Corp.");
    hub.dispose();
  });
});

describe("isDemoBuffer (v0.1 live wiring: the label follows the data shown)", () => {
  it("is true only for fixtures the adapter served, never for a real buffer after a fallback", async () => {
    let open = false;
    const real = encodeRows(DATASET_SCHEMAS["ref.profile"], []);
    const inner = fakeRealHub(real);
    const hub = withDemoFallback(
      {
        ...inner,
        queryArrowBatch: (r) => (open ? inner.queryArrowBatch(r) : Promise.reject({ kind: "not_ready", detail: { component: "storage" } })),
      },
      { frozen: true },
    );
    const demo = await hub.queryArrowBatch(ohlcv());
    expect(hub.isDemoBuffer(demo)).toBe(true);
    open = true;
    const after = await hub.queryArrowBatch(ohlcv());
    expect(after).toBe(real);
    expect(hub.isDemoBuffer(after)).toBe(false);
    // demoServed keeps its contract (never flips back); isDemoBuffer is per buffer.
    expect(hub.demoServed).toBe(true);
    hub.dispose();
  });

  it("marks the fixture a mock hub's zero-length answer is replaced with", async () => {
    const hub = withDemoFallback(mockHub(), { frozen: true });
    const buf = await hub.queryArrowBatch(ohlcv());
    expect(buf.byteLength).toBeGreaterThan(0);
    expect(hub.isDemoBuffer(buf)).toBe(true);
    hub.dispose();
  });
});
