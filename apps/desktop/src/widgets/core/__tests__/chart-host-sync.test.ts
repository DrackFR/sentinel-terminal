// @vitest-environment jsdom
// SPEC-0006 A4.2 (X-06-A4-3), review fix: a G panel restored at launch mounts before storage opens.
// Its first history fetch is `not_ready` (the DEMO adapter serves the fallback), and the host sync
// must still run and re-read storage instead of being skipped as "demo".
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { linkHub } from "../chart/link/hub";
import { mountChart } from "../chart/widget";
import { encodeOhlcv, encodeQuotes } from "../data/arrow";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { resetDemoUserState } from "../data/user-state";
import type { DataHubClient } from "../../../registry/contracts";
import { DAY, clearRoot, fakeHub, makeCtx, setTokens, settle, stubRaf, weekdayBars } from "./helpers/chart-harness";
import { lwc } from "./helpers/fake-lwc";
import { clearLogs, recentLogs } from "../../../telemetry/logger";

const FIGI = demoSecurityBySymbol("AVGO")?.figi ?? "";

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
});

afterEach(() => {
  vi.unstubAllGlobals();
  clearRoot();
});

describe("G host sync at cold start", () => {
  it("a restored G panel whose first fetch is not_ready still syncs and re-reads", async () => {
    let storageOpen = false;
    const stored = encodeOhlcv(weekdayBars(30, Math.floor(Date.now() / 1000) - 60 * DAY));
    const base = fakeHub(async () => {
      if (!storageOpen) throw { kind: "not_ready", detail: { component: "storage" } };
      return stored;
    });
    const syncCalls: unknown[] = [];
    const hub: DataHubClient & { queries: unknown[] } = {
      queries: base.queries,
      subscribeTopic: (t, cb) => base.subscribeTopic(t, cb),
      queryArrowBatch: (q) => base.queryArrowBatch(q),
      executeControlCommand: <T,>(name: string, payload: unknown): Promise<T> => {
        if (name !== "request_ohlcv_sync") return Promise.reject(new Error("unexpected"));
        syncCalls.push(payload);
        // Storage opened and the host is up by the time the sync answers.
        storageOpen = true;
        return Promise.resolve({ state: "completed" } as T);
      },
    };
    const el = document.createElement("div");
    document.body.append(el);
    const h = mountChart(el, makeCtx(hub, { figi: FIGI, symbol: "AVGO US" }));
    await settle(80);
    expect(syncCalls).toEqual([
      { args: { figi: FIGI, ticker: "AVGO", exchange: "US", startDate: null, endDate: null, force: false } },
    ]);
    // First read (not_ready, demo fallback), then the re-read after `completed`.
    expect(hub.queries.length).toBeGreaterThanOrEqual(2);
    h.unmount();
    await settle(5);
  });

  // v0.1 live wiring: the label follows the data drawn, not "anything was ever demo-served".
  function coldStartHub(opts: { syncState?: string; syncError?: unknown; neverOpens?: boolean } = {}) {
    let storageOpen = false;
    const stored = encodeOhlcv(weekdayBars(30, Math.floor(Date.now() / 1000) - 60 * DAY));
    const base = fakeHub(async () => {
      if (!storageOpen) throw { kind: "not_ready", detail: { component: "storage" } };
      return stored;
    });
    const hub: DataHubClient & { queries: unknown[]; emit: typeof base.emit } = {
      queries: base.queries,
      emit: (t, b, m) => base.emit(t, b, m),
      subscribeTopic: (t, cb) => base.subscribeTopic(t, cb),
      queryArrowBatch: (q) => base.queryArrowBatch(q),
      executeControlCommand: <T,>(name: string): Promise<T> => {
        if (name !== "request_ohlcv_sync") return Promise.reject(new Error("unexpected"));
        if (!opts.neverOpens) storageOpen = true;
        if (opts.syncError !== undefined) return Promise.reject(opts.syncError);
        return Promise.resolve({ state: opts.syncState ?? "completed" } as T);
      },
    };
    return hub;
  }

  it("real bars re-read after a cold-start demo fallback drop the Demo data label", async () => {
    const hub = coldStartHub();
    const el = document.createElement("div");
    document.body.append(el);
    const ctx = makeCtx(hub, { figi: FIGI, symbol: "AVGO US" });
    const h = mountChart(el, ctx);
    await settle(80);
    expect(hub.queries.length).toBeGreaterThanOrEqual(2);
    expect(el.querySelector(".ui-demo-badge")).toBeNull();
    const last = ctx.freshness[ctx.freshness.length - 1];
    expect(last?.code).toBe("*");
    expect(last?.sourceProvider).toBe("datahub");
    h.unmount();
    await settle(5);
  });

  it("demo bars stay labelled when storage never opens and the sync fails", async () => {
    const hub = coldStartHub({ neverOpens: true, syncError: { kind: "host", detail: { code: "MISSING_CREDENTIAL" } } });
    const el = document.createElement("div");
    document.body.append(el);
    const ctx = makeCtx(hub, { figi: FIGI, symbol: "AVGO US" });
    const h = mountChart(el, ctx);
    await settle(80);
    expect(el.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    expect(ctx.freshness[ctx.freshness.length - 1]?.sourceProvider).toBe("demo");
    h.unmount();
    await settle(5);
  });

  it("a quote frame without rows (STALE, epoch) does not override the history's * badge", async () => {
    const raf = stubRaf();
    const hub = coldStartHub({ syncState: "fresh" });
    const el = document.createElement("div");
    document.body.append(el);
    const ctx = makeCtx(hub, { figi: FIGI, symbol: "AVGO US" });
    const h = mountChart(el, ctx);
    await settle(80);
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([]), { code: "STALE", sourceProvider: "datahub", updatedAtUtc: "1970-01-01T00:00:00Z" });
    await settle(10);
    raf.flush();
    expect(ctx.freshness.every((m) => m.code !== "STALE")).toBe(true);
    expect(ctx.freshness[ctx.freshness.length - 1]?.code).toBe("*");
    h.unmount();
    await settle(5);
  });

  it("a refused sync shows no empty-state statement over bars the adjustment fallback drew", async () => {
    const stored = encodeOhlcv(weekdayBars(30, Math.floor(Date.now() / 1000) - 60 * DAY));
    const base = fakeHub(async (q) => {
      if (q.mode !== "Raw") throw { kind: "adjustment_unavailable" };
      await new Promise<void>((r) => setTimeout(r, 5));
      return stored;
    });
    const hub: DataHubClient = {
      subscribeTopic: (t, cb) => base.subscribeTopic(t, cb),
      queryArrowBatch: (q) => base.queryArrowBatch(q),
      executeControlCommand: <T,>(): Promise<T> => Promise.reject({ kind: "vault_locked" }),
    };
    const el = document.createElement("div");
    document.body.append(el);
    const h = mountChart(el, makeCtx(hub, { figi: FIGI, symbol: "AVGO US" }));
    await settle(80);
    expect(base.queries.map((q) => q.mode)).toEqual(["SplitAdjusted", "Raw"]);
    expect(el.textContent).not.toContain("Vault locked.");
    h.unmount();
    await settle(5);
  });
});

describe("G profile zone without a profile source (v0.1 polish)", () => {
  async function mountWithProfileError(profileError: unknown): Promise<string[]> {
    const stored = encodeOhlcv(weekdayBars(30, Math.floor(Date.now() / 1000) - 60 * DAY));
    const base = fakeHub(async () => stored);
    const hub: DataHubClient = {
      subscribeTopic: (t, cb) => base.subscribeTopic(t, cb),
      queryArrowBatch: (q) => (q.kind === "dataset" ? Promise.reject(profileError) : base.queryArrowBatch(q)),
      executeControlCommand: <T,>(): Promise<T> => Promise.resolve({ state: "fresh" } as T),
    };
    clearLogs();
    const el = document.createElement("div");
    document.body.append(el);
    const h = mountChart(el, makeCtx(hub, { figi: FIGI, symbol: "PETR4 B3" }));
    await settle(80);
    h.unmount();
    await settle(5);
    return recentLogs()
      .filter((r) => r.level === "warn" || r.level === "error")
      .map((r) => r.message);
  }

  it("no C1 dataset backend yet (not_ready) is not a status-bar warning", async () => {
    const warns = await mountWithProfileError({ kind: "not_ready", detail: { component: "fetch_dataset_arrow" } });
    expect(warns).not.toContain("chart profile unavailable");
    expect(warns).toEqual([]);
  });

  it("a real profile failure stays a warning", async () => {
    const warns = await mountWithProfileError({ kind: "storage", detail: { message: "io" } });
    expect(warns).toContain("chart profile unavailable");
  });
});
