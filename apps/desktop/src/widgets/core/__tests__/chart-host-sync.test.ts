// @vitest-environment jsdom
// SPEC-0006 A4.2 (X-06-A4-3), review fix: a G panel restored at launch mounts before storage opens.
// Its first history fetch is `not_ready` (the DEMO adapter serves the fallback), and the host sync
// must still run and re-read storage instead of being skipped as "demo".
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { linkHub } from "../chart/link/hub";
import { mountChart } from "../chart/widget";
import { encodeOhlcv } from "../data/arrow";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { resetDemoUserState } from "../data/user-state";
import type { DataHubClient } from "../../../registry/contracts";
import { DAY, clearRoot, fakeHub, makeCtx, setTokens, settle, weekdayBars } from "./helpers/chart-harness";
import { lwc } from "./helpers/fake-lwc";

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
});
