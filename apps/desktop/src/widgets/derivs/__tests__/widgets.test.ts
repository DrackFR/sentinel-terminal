// @vitest-environment jsdom
// Derivatives / FX pack widgets (SPEC-0021 A5): registrations, the requests each panel sends, host values on
// screen, honest statements for B3 options and personal use off, OVME prefill, unmount. Synthetic buffers.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { WIDGET_REGISTRATIONS } from "../index";
import { allqBuffer, bookBuffer, chainBuffer, fundingBuffer, fxBuffer, overviewBuffer, tradesBuffer } from "./fixtures";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
  readonly asOfUtc: string;
}

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params, asOfUtc: request.asOfUtc };
      queries.push(q);
      try {
        return Promise.resolve(serve(q));
      } catch (e) {
        return Promise.reject(e);
      }
    },
  };
}

const serveAll = (q: Query): ArrayBuffer => {
  switch (q.dataset) {
    case "opt.chain":
      return chainBuffer();
    case "opt.overview":
      return overviewBuffer();
    case "fx.snapshot":
      return fxBuffer();
    case "perp.book":
      return bookBuffer();
    case "perp.trades":
      return tradesBuffer();
    case "perp.funding":
      return fundingBuffer();
    case "allq.quotes":
      return allqBuffer(q.params["class"] === "equity" ? "equity" : "crypto");
    default:
      throw new Error(`unexpected ${q.dataset}`);
  }
};

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: code,
    invokedCode: code,
    tickerGroup: "none",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    openFunction: vi.fn(),
    ...extra,
  };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 4; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

function mount(ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}

const text = (): string => host.textContent ?? "";

let host: HTMLElement;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("registrations", () => {
  it("registers the batch-E codes and their catalog aliases", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes);
    expect(codes).toEqual(["OMON", "VOMON", "OVD", "OVME", "FX", "FXIP", "FXG", "HYPE", "PERP", "DOM", "TAS", "ALLQ"]);
    for (const r of WIDGET_REGISTRATIONS) expect(r.supportedAssetClasses.length).toBeGreaterThan(0);
  });
});

describe("OMON", () => {
  it("asks for the panel's underlying at now and shows calls and puts by strike", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "OMON", { symbolDisplay: "XYZ US" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "opt.chain", key: "XYZ", params: {} });
    expect(Number.isNaN(Date.parse(hub.queries[0]?.asOfUtc ?? ""))).toBe(false);
    expect(text()).toContain("Strike");
    expect(text()).toContain("3.90"); // 100 call bid
    expect(text()).toContain("25.0%"); // 100 call IV
    expect(text()).toContain("Personal use");
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });
  it("says B3 options are not covered instead of showing values", async () => {
    const hub = hubOf(() => chainBuffer({ empty: true, reason: "NOT_COVERED", symbol: "PETR4.SA" }));
    const w = mount(ctxOf(hub, "OMON", { symbolDisplay: "PETR4 B3" }));
    await settle();
    expect(hub.queries[0]?.key).toBe("PETR4.SA");
    expect(text()).toContain("Option chains are not covered for this market.");
    expect(text()).not.toContain("Personal use ·");
    w.unmount();
  });
  it("says personal use is off when the host has no source", async () => {
    const hub = hubOf(() => chainBuffer({ empty: true, reason: "NO_SOURCE" }));
    const w = mount(ctxOf(hub, "VOMON", { commandCode: "OMON", symbolDisplay: "XYZ" }));
    await settle();
    expect(text()).toContain("No source for option chains.");
    w.unmount();
  });
  it("opens OVME on the selected strike", async () => {
    const hub = hubOf(serveAll);
    const ctx = ctxOf(hub, "OMON", { symbolDisplay: "XYZ" });
    const w = mount(ctx);
    await settle();
    const ovme = [...host.querySelectorAll("button")].find((b) => b.textContent === "OVME");
    ovme?.click();
    expect(ctx.openFunction).toHaveBeenCalledWith("OVME", { symbolDisplay: "XYZ", modifier: expect.stringMatching(/^C100@\d+$/) });
    w.unmount();
  });
});

describe("OVD", () => {
  it("shows put/call ratios, ATM IV and the smile of the nearest expiry", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "OVD", { symbolDisplay: "XYZ" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "opt.overview", key: "XYZ" });
    expect(text()).toContain("P/C vol");
    expect(text()).toContain("1.04"); // 1110 / 1070
    expect(text()).toContain("25.5%");
    expect(host.querySelectorAll("polyline")).toHaveLength(2);
    w.unmount();
  });
});

describe("OVME", () => {
  it("prefills from the chain contract in the modifier and values it", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "OVME", { symbolDisplay: "XYZ", modifier: "P90@1800054000" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "opt.chain", key: "XYZ", params: { expiry: "1800054000" } });
    const values = [...host.querySelectorAll("input")].map((i) => i.value);
    expect(values).toContain("101");
    expect(values).toContain("90");
    expect(values).toContain("34");
    expect(text()).toContain("Black-Scholes-Merton · put");
    expect(text()).toContain("Implied vol");
    expect(text()).toMatch(/Delta−0\.\d{4}/);
    w.unmount();
  });
});

describe("FX", () => {
  it("lists pairs with personal-use labels and crosses them in the matrix", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "FX"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "fx.snapshot", key: "FX.DEFAULT" });
    expect(text()).toContain("EUR/USD");
    expect(text()).toContain("1.1000");
    expect(text()).toContain("Personal use, delayed");
    w.unmount();
    const m = mount(ctxOf(hub, "FX", { invokedCode: "FXG" }));
    await settle();
    expect(text()).toContain("5.5000"); // EUR → BRL
    m.unmount();
  });
  it("shows PTAX fixings when personal use is off", async () => {
    const hub = hubOf(() => fxBuffer(false));
    const w = mount(ctxOf(hub, "FX"));
    await settle();
    expect(text()).toContain("PTAX 2026-12-08");
    expect(text()).toContain("personal-use quotes off");
    expect(text()).not.toContain("Personal use ·");
    w.unmount();
  });
});

describe("perps", () => {
  it("HYPE shows the contract, book, funding and trades of the panel's coin", async () => {
    const hub = hubOf(serveAll);
    const ctx = ctxOf(hub, "HYPE", { symbolDisplay: "BTCUSDT" });
    const w = mount(ctx);
    await settle();
    // Venue data polled every few seconds is classified by age, never reported as delayed (`*`).
    const reported = vi.mocked(ctx.onFreshnessChange).mock.calls.map(([m]) => m.code);
    expect(reported.length).toBeGreaterThan(0);
    expect(reported).not.toContain("*");
    expect(text()).toContain("Personal use · venue public data");
    expect(hub.queries.map((q) => q.dataset).sort()).toEqual(["perp.book", "perp.funding", "perp.trades"]);
    expect(hub.queries.every((q) => q.key === "BTC" && q.params["venue"] === "hyperliquid")).toBe(true);
    expect(text()).toContain("90,000.0");
    expect(text()).toContain("+0.0100%"); // funding 8h
    expect(text()).toContain("Funding history");
    w.unmount();
  });
  it("DOM shows the ladder with cumulative size", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "DOM", { symbolDisplay: "ETH" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "perp.book", key: "ETH" });
    expect(text()).toContain("Bid cum");
    expect(text()).toContain("3.5000");
    expect(text()).toContain("spread");
    w.unmount();
  });
  it("TAS shows the tape newest first", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "TAS"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "perp.trades", key: "BTC" });
    expect(text()).toContain("Buy");
    expect(text()).toContain("Sell");
    expect(text()).toContain("3 prints");
    w.unmount();
  });
});

describe("ALLQ", () => {
  it("compares crypto venues", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "ALLQ", { symbolDisplay: "BTC" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "allq.quotes", key: "BTC", params: { class: "crypto" } });
    expect(text()).toContain("hyperliquid");
    expect(text()).toContain("Funding 8h");
    w.unmount();
  });
  it("shows ADR parity for a B3 equity", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "ALLQ", { symbolDisplay: "PETR4 B3" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "allq.quotes", key: "PETR4.SA", params: { class: "equity" } });
    expect(text()).toContain("PBR-A");
    expect(text()).toContain("8.200");
    expect(text()).toContain("+2.50");
    w.unmount();
  });
});
