// @vitest-environment jsdom
// v0.1 polish: the DES price card shows the host-sync failure as a plain sentence (the one
// host-sync mapping) when no stored bar is drawn, instead of only logging the raw code.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { lwc } from "./helpers/fake-lwc";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeOhlcv } from "../data/arrow";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { RAW_PRICES_REFUSED_LEAD, RAW_PRICES_REFUSED_REST } from "../data/host-sync";
import { mountDes } from "../des";
import { DAY, setTokens, weekdayBars } from "./helpers/chart-harness";

const PETR4 = demoSecurityBySymbol("PETR4");
const FIGI = PETR4?.figi ?? "BBG000BF4R45";

/** A real (non-mock) hub: zero-row but non-empty Arrow history, no C1 datasets, no quotes. */
function liveHub(onSync: () => Promise<unknown>, stored: number): { hub: DataHubClient; syncs: number } {
  const state = { hub: undefined as unknown as DataHubClient, syncs: 0 };
  const bars = encodeOhlcv(weekdayBars(stored, Math.floor(Date.now() / 1000) - (stored + 5) * DAY));
  state.hub = {
    subscribeTopic: () => Promise.reject({ kind: "invalid_topic", detail: {} }),
    queryArrowBatch: async (q) => {
      if (q.kind === "ohlcv") return bars.slice(0);
      throw { kind: "not_ready", detail: { component: "fetch_dataset_arrow" } };
    },
    executeControlCommand: <T,>(name: string): Promise<T> => {
      if (name !== "request_ohlcv_sync") return Promise.reject(new Error("unexpected"));
      state.syncs += 1;
      return onSync() as Promise<T>;
    },
  };
  return state;
}

function ctx(hub: DataHubClient): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "DES",
    invokedCode: "DES",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: FIGI,
    symbolDisplay: "PETR4 B3",
  };
}

const settle = async (): Promise<void> => {
  for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 0));
};

let container: HTMLElement;
beforeEach(() => {
  window.history.replaceState(null, "", "/");
  setTokens();
  lwc.reset();
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => setTimeout(() => cb(performance.now()), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  container = document.createElement("div");
  document.body.append(container);
});
afterEach(() => {
  container.remove();
  vi.unstubAllGlobals();
});

describe("DES price card after a failed host sync", () => {
  it("a raw-price refusal with no stored bars shows the plain sentence, not the code", async () => {
    const h = liveHub(() => Promise.reject({ kind: "host", detail: { code: "PRODUCER_BASIS" } }), 0);
    const des = mountDes(container, ctx(h.hub));
    await des.ready;
    await settle();
    expect(h.syncs).toBe(1);
    const text = container.querySelector(".des__price")?.textContent ?? container.textContent ?? "";
    expect(text).toContain(RAW_PRICES_REFUSED_LEAD);
    expect(text).toContain(RAW_PRICES_REFUSED_REST);
    expect(container.textContent).not.toContain("PRODUCER_BASIS");
    des.unmount();
  });

  it("stored bars stay drawn: a failed sync adds no statement over them", async () => {
    const h = liveHub(() => Promise.reject({ kind: "host", detail: { code: "MISSING_CREDENTIAL" } }), 30);
    const des = mountDes(container, ctx(h.hub));
    await des.ready;
    await settle();
    expect(h.syncs).toBe(1);
    expect(container.textContent).not.toContain("No API key for this market.");
    des.unmount();
  });
});
