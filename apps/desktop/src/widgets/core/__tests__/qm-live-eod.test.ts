// @vitest-environment jsdom
// v0.1 live QM: outside demo mode, rows show the last stored daily session (last close, 1-day change
// against the session before it, volume) with the `*` badge; each row asks the host to sync once
// through a bounded pool and is re-read on `completed`/`fresh`; rows without data show no demo number;
// a raw-price refusal is a plain sentence. Demo mode keeps its fixtures.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, OhlcvArrowQuery } from "../../../registry/contracts";
import type { PanelHost } from "../../../ui";
import { registerPanelHost } from "../../../ui";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { allocBars, type Bars } from "../chart/core/types";
import { decodeQuoteRows, encodeOhlcv } from "../data/arrow";
import { RAW_PRICES_REFUSED_LEAD, RAW_PRICES_REFUSED_REST } from "../data/host-sync";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import { mountQm } from "../qm";
import { MAX_SYNC_CONCURRENCY, createPool, eodFromBars, sessionDisplayNs } from "../qm/eod";
import { LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists/doc";
import { createFakeHub, createMockHub, defineFakeViewer, engine, makeCtx, settle, type FakeHub } from "./helpers/qm-fakes";

vi.mock("../../../ui/engines/perspective", async () => (await import("./helpers/qm-fakes")).fakePerspectiveModule());

const DAY = 86_400;
const NOT_READY = { kind: "not_ready", detail: { component: "fetch_dataset_arrow" } };

/** Daily bars at 00:00 UTC of `days` (seconds), closes `closes`, volumes 1000 × (i + 1). */
function bars(days: readonly number[], closes: readonly number[]): Bars {
  const b = allocBars(days.length);
  days.forEach((d, i) => {
    const c = closes[i] ?? Number.NaN;
    b.time[i] = d;
    b.open[i] = c;
    b.high[i] = c;
    b.low[i] = c;
    b.close[i] = c;
    b.volume[i] = 1000 * (i + 1);
  });
  return b;
}

describe("eodFromBars (D3)", () => {
  const now = Date.parse("2026-12-09T12:00:00Z");
  const d = (iso: string): number => Date.parse(iso) / 1000;

  it("last = the last session at or before now; prev = the session just before it; never a future bar", () => {
    const b = bars([d("2026-12-04T00:00:00Z"), d("2026-12-07T00:00:00Z"), d("2026-12-08T00:00:00Z"), d("2026-12-10T00:00:00Z")], [10, 11, 12, 99]);
    const row = eodFromBars("F", b, now);
    expect(row).toEqual({ figi: "F", last: 12, prevClose: 11, volume: 3000, tsNs: d("2026-12-08T00:00:00Z") * 1e9 });
  });

  it("one stored session: no previous close; nothing at or before now: null", () => {
    expect(eodFromBars("F", bars([d("2026-12-08T00:00:00Z")], [12]), now)?.prevClose).toBeNull();
    expect(eodFromBars("F", bars([d("2026-12-10T00:00:00Z")], [12]), now)).toBeNull();
    expect(eodFromBars("F", allocBars(0), now)).toBeNull();
  });
});

describe("sessionDisplayNs", () => {
  it("stamps the session date at noon UTC, so the exchange-local date is the session's", () => {
    const d8 = Date.parse("2026-12-08T00:00:00Z") * 1e6;
    expect(sessionDisplayNs(d8)).toBe(Date.parse("2026-12-08T12:00:00Z") * 1e6);
    // In Sao Paulo (UTC-3) that is 09:00 on Dec 8, not Dec 7.
    expect(new Date(sessionDisplayNs(d8) / 1e6 - 3 * 3_600_000).toISOString().slice(0, 10)).toBe("2026-12-08");
  });
});

describe("createPool", () => {
  it("never runs more than its limit at once and runs every job", async () => {
    const pool = createPool(2);
    let running = 0;
    let peak = 0;
    const gates: (() => void)[] = [];
    const jobs = Array.from({ length: 5 }, (_, i) =>
      pool.run(async () => {
        running++;
        peak = Math.max(peak, running);
        await new Promise<void>((r) => gates.push(r));
        running--;
        return i;
      }),
    );
    for (let i = 0; i < 20 && gates.length > 0; i++) {
      gates.shift()?.();
      await settle(20);
    }
    while (gates.length > 0) {
      gates.shift()?.();
      await settle(20);
    }
    expect(await Promise.all(jobs)).toEqual([0, 1, 2, 3, 4]);
    expect(peak).toBe(2);
  });
});

// ------------------------------------------------------------------------------------ QM widget

const PETR4 = { figi: "BBG000BF4R45", symbol: "PETR4 B3" };
const VALE3 = { figi: "BBG000BHCRF4", symbol: "VALE3 B3" };
const MGLU3 = { figi: "BBG000BZ1NT7", symbol: "MGLU3 B3" };
const ITUB4 = { figi: "BBG000BBP9W4", symbol: "ITUB4 B3" };
const AAPL = { figi: "BBG000B9XRY4", symbol: "AAPL US" };
const ALL = [PETR4, VALE3, MGLU3, ITUB4, AAPL];

function storeWith(items: readonly { figi: string; symbol: string }[]) {
  return createMemoryUserState([
    [LISTS_NS, ORDER_KEY, JSON.stringify(["MAIN"])],
    [LISTS_NS, "MAIN", serializeListDoc({ v: 1, name: "MAIN", items, cols: null })],
  ]);
}

interface LiveHub extends FakeHub {
  readonly syncs: { figi: string; ticker: string; exchange: string | null }[];
  peak: number;
}

/**
 * A real (non-mock) hub: datasets are not_ready (no C1 backend yet), quote topics send only the
 * zero-row status frame, OHLCV reads storage. `stored` FIGIs have bars only after their sync ran
 * (`completed`); `refuse` FIGIs fail their sync with that host code.
 */
function liveHub(o: { stored: Set<string>; refuse?: Record<string, string>; nowSec: number }): LiveHub {
  const synced = new Set<string>();
  let inFlight = 0;
  const hub = createFakeHub(async (req) => {
    const r = req as ArrowQueryRequest;
    if (r.kind === "dataset") throw NOT_READY;
    if (r.kind !== "ohlcv") throw { kind: "invalid_request" };
    if (!o.stored.has(r.figi) || !synced.has(r.figi)) return encodeOhlcv(allocBars(0));
    const days = [o.nowSec - 3 * DAY, o.nowSec - 2 * DAY, o.nowSec - DAY, o.nowSec + DAY];
    return encodeOhlcv(bars(days, [20, 21, 22.5, 999]));
  }) as LiveHub;
  Object.assign(hub, { syncs: [], peak: 0 });
  const base = hub.subscribeTopic.bind(hub);
  hub.subscribeTopic = async (topic, cb) => {
    const unsub = await base(topic, cb);
    // The hub's initial status frame of a never-fed topic: zero rows, STALE, epoch.
    queueMicrotask(() => cb(new ArrayBuffer(0), { code: "STALE", sourceProvider: "datahub", updatedAtUtc: "1970-01-01T00:00:00.000Z" }));
    return unsub;
  };
  hub.executeControlCommand = async <T,>(name: string, payload: unknown): Promise<T> => {
    if (name !== "request_ohlcv_sync") throw new Error("unexpected");
    const args = (payload as { args: { figi: string; ticker: string; exchange: string | null } }).args;
    hub.syncs.push({ figi: args.figi, ticker: args.ticker, exchange: args.exchange });
    inFlight++;
    hub.peak = Math.max(hub.peak, inFlight);
    await settle(5);
    inFlight--;
    const code = o.refuse?.[args.figi];
    if (code !== undefined) throw { kind: "host", detail: { code } };
    synced.add(args.figi);
    return { state: "completed" } as T;
  };
  return hub;
}

function fakeHost(): PanelHost & { freshnessDemo: boolean[] } {
  const demo: boolean[] = [];
  const noop = (): void => undefined;
  return {
    freshnessDemo: demo,
    panelId: "qm-1",
    initialFunctionTab: undefined,
    setFunctionTabs: noop,
    setActiveFunctionTab: noop,
    clearFunctionTabs: noop,
    setExportHandler: noop,
    setSettingsRenderer: noop,
    setHelp: noop,
    setTitleSuffix: noop,
    setDemoData: (on: boolean) => void demo.push(on),
    setBusy: noop,
    setRefreshHandler: noop,
  };
}

function table() {
  const t = engine.clients[engine.clients.length - 1]?.tables[0];
  if (t === undefined) throw new Error("no table");
  return t;
}

/** The last quote buffer written for `figi` (EOD rows go through the quote path). */
function lastQuote(figi: string) {
  const bufs = table().update.mock.calls.map((c) => c[0]).filter((d): d is ArrayBuffer => d instanceof ArrayBuffer);
  let out;
  for (const b of bufs) for (const q of decodeQuoteRows(b)) if (q.figi === figi) out = q;
  return out;
}

let container: HTMLElement;
beforeEach(() => {
  defineFakeViewer();
  engine.reset();
  resetDemoUserState();
  localStorage.clear();
  clearLogs();
  window.history.replaceState(null, "", "/");
  container = document.createElement("div");
  document.body.append(container);
});
afterEach(() => {
  container.remove();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("QM live end-of-day rows (v0.1)", () => {
  it("rows with stored bars show last close, change against the previous session, volume and `*`; syncs are bounded", async () => {
    const nowSec = Math.floor(Date.now() / 1000);
    const hub = liveHub({ stored: new Set(ALL.map((i) => i.figi)), nowSec });
    const host = fakeHost();
    registerPanelHost(container, host);
    const fresh: string[] = [];
    const ctx = makeCtx(hub, { userState: storeWith(ALL) });
    ctx.onFreshnessChange = (m) => void fresh.push(`${m.code}|${m.sourceProvider}`);
    const w = mountQm(container, ctx);
    await settle(3000);

    // One sync per row, the typed listing, never more than MAX_SYNC_CONCURRENCY at once.
    expect(hub.syncs.map((s) => `${s.ticker} ${s.exchange}`).sort()).toEqual(["AAPL US", "ITUB4 B3", "MGLU3 B3", "PETR4 B3", "VALE3 B3"]);
    expect(hub.peak).toBeLessThanOrEqual(MAX_SYNC_CONCURRENCY);
    expect(hub.peak).toBe(2);

    // Re-read after `completed`: the last session at or before now (22.5), never the future bar (999).
    const q = lastQuote(PETR4.figi);
    expect(q?.last).toBe(22.5);
    expect(q?.volume).toBe(3000);
    expect(Number.isNaN(q?.bid ?? 0)).toBe(true);
    const row = table().rows.get(PETR4.figi);
    expect(row?.["prev_close"]).toBe(21);
    expect(row?.["fresh"]).toBe("*");
    expect(fresh[fresh.length - 1]).toBe("*|datahub");
    // D3: every read is as of now, and ends at now.
    const reads = hub.queries.filter((x): x is OhlcvArrowQuery => (x as { kind: string }).kind === "ohlcv");
    expect(reads.length).toBeGreaterThan(0);
    for (const r of reads) {
      expect(Math.abs(Date.parse(r.asOfUtc) - Date.now())).toBeLessThan(60_000);
      expect(Number(r.endNs / 1_000_000n)).toBeLessThanOrEqual(Date.now());
    }
    // Live: no demo label, no demo number.
    expect(host.freshnessDemo.includes(true)).toBe(false);
    expect(recentLogs().filter((r) => r.level === "warn" || r.level === "error")).toEqual([]);
    w.unmount();
  });

  it("a row without data keeps missing cells; a raw-price refusal is a plain sentence naming the row", async () => {
    const nowSec = Math.floor(Date.now() / 1000);
    const hub = liveHub({ stored: new Set([PETR4.figi]), refuse: { [VALE3.figi]: "PRODUCER_BASIS" }, nowSec });
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([PETR4, VALE3]) }));
    await settle(2000);
    expect(lastQuote(PETR4.figi)?.last).toBe(22.5);
    expect(lastQuote(VALE3.figi)).toBeUndefined();
    expect(table().rows.get(VALE3.figi)?.["prev_close"] ?? null).toBeNull();
    const note = container.querySelector(".qm__note")?.textContent ?? "";
    expect(note).toBe(`VALE3 B3: ${RAW_PRICES_REFUSED_LEAD} ${RAW_PRICES_REFUSED_REST}`);
    expect(note).not.toContain("PRODUCER_BASIS");
    w.unmount();
  });

  it("demo mode keeps its fixtures and never asks the host", async () => {
    const hub = createMockHub();
    const sync = vi.spyOn(hub, "executeControlCommand");
    const w = mountQm(container, makeCtx(hub));
    await settle(500);
    expect(table().rows.size).toBeGreaterThan(0);
    expect(sync).not.toHaveBeenCalled();
    w.unmount();
  });
});
