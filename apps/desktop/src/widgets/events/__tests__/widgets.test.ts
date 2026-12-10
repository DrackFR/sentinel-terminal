// @vitest-environment jsdom
// News / events / prediction pack (SPEC-0021 A7): registrations, the requests each panel sends, host values
// on screen, honest statements when personal use is off, unmount. Synthetic buffers only (made-up markets,
// tickers and numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable } from "../../monitors/data/arrow";
import { decodeHalts, decodePredBook, decodePredHistory, decodePredMarkets, haltReasonText } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";
import { probText, ptsText } from "../prediction";

const NOW_MS = Date.UTC(2026, 11, 9, 15, 0, 0);

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params };
      queries.push(q);
      try {
        return Promise.resolve(serve(q));
      } catch (e) {
        return Promise.reject(e);
      }
    },
  };
}

const status = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });
const live = (source: string, personal: boolean, extra: Record<string, unknown> = {}): Record<string, string> =>
  status({ state: "live", reason: null, source, personal_use: personal, known_at_ms: NOW_MS, refreshing: false, ...extra });
const off = (source: string): Record<string, string> => status({ state: "unavailable", reason: "NO_SOURCE", source, personal_use: true, known_at_ms: null, refreshing: false });

function marketsBuffer(venue: string): ArrayBuffer {
  return encodeTable(
    [
      { name: "event_id", type: "utf8", values: ["E1", "E1"] },
      { name: "event_title", type: "utf8", values: ["Test central bank decision", "Test central bank decision"] },
      { name: "market_id", type: "utf8", values: ["M-CUT", "M-HOLD"] },
      { name: "outcome", type: "utf8", values: ["Cut", "Hold"] },
      { name: "category", type: "utf8", values: ["FED", "FED"] },
      { name: "probability", type: "f64", values: [0.425, 0.575] },
      { name: "bid", type: "f64", values: [0.42, 0.57] },
      { name: "ask", type: "f64", values: [0.43, 0.58] },
      { name: "last", type: "f64", values: [0.43, null] },
      { name: "change_24h", type: "f64", values: [0.031, -0.031] },
      { name: "volume", type: "f64", values: [125_000, 98_000] },
      { name: "volume_24h", type: "f64", values: [12_000, 8_000] },
      { name: "liquidity", type: "f64", values: [5_000, null] },
      { name: "open_interest", type: "f64", values: [null, null] },
      { name: "close_ms", type: "f64", values: [NOW_MS + 86_400_000, NOW_MS + 86_400_000] },
      { name: "url", type: "utf8", values: [null, null] },
      { name: "book_key", type: "utf8", values: ["TOKCUT", "TOKHOLD"] },
    ],
    live(venue, true, { venue, view: "markets", category: "FED", volume_unit: venue === "kalshi" ? "contracts" : "usd" }),
  );
}

const bookBuffer = (): ArrayBuffer =>
  encodeTable(
    [
      { name: "side", type: "utf8", values: ["bid", "bid", "ask"] },
      { name: "price", type: "f64", values: [0.42, 0.41, 0.43] },
      { name: "size", type: "f64", values: [1500, 900, 2100] },
    ],
    live("polymarket", true),
  );

const historyBuffer = (): ArrayBuffer =>
  encodeTable(
    [
      { name: "at_ms", type: "f64", values: [NOW_MS - 7_200_000, NOW_MS - 3_600_000, NOW_MS] },
      { name: "probability", type: "f64", values: [0.38, 0.4, 0.425] },
    ],
    live("polymarket", true),
  );

const haltsBuffer = (): ArrayBuffer =>
  encodeTable(
    [
      { name: "symbol", type: "utf8", values: ["TSTA", "TSTB"] },
      { name: "name", type: "utf8", values: ["Test Alpha Inc", "Test Beta Corp"] },
      { name: "market", type: "utf8", values: ["NASDAQ", "NYSE"] },
      { name: "reason", type: "utf8", values: ["LUDP", "T1"] },
      { name: "halted_ms", type: "f64", values: [NOW_MS - 600_000, NOW_MS - 3_600_000] },
      { name: "resume_quote_ms", type: "f64", values: [NOW_MS - 300_000, null] },
      { name: "resumed_ms", type: "f64", values: [NOW_MS - 300_000, null] },
    ],
    live("nasdaq_trader", false),
  );

const ipoBuffer = (): ArrayBuffer =>
  encodeTable(
    [
      { name: "status", type: "utf8", values: ["upcoming", "priced"] },
      { name: "symbol", type: "utf8", values: ["NEWC", "OLDC"] },
      { name: "company", type: "utf8", values: ["New Test Co", "Old Test Co"] },
      { name: "exchange", type: "utf8", values: ["NASDAQ Global", "NYSE"] },
      { name: "price", type: "f64", values: [null, 18] },
      { name: "price_range", type: "utf8", values: ["14.00-16.00", null] },
      { name: "shares", type: "f64", values: [10_000_000, 5_000_000] },
      { name: "amount", type: "f64", values: [150_000_000, 90_000_000] },
      { name: "date", type: "utf8", values: ["2026-12-12", "2026-12-03"] },
    ],
    live("nasdaq", true),
  );

const trendBuffer = (): ArrayBuffer =>
  encodeTable(
    [
      { name: "rank", type: "f64", values: [1, 2] },
      { name: "symbol", type: "utf8", values: ["TSTA", "TSTB"] },
      { name: "name", type: "utf8", values: ["Test Alpha Inc", null] },
      { name: "price", type: "f64", values: [12.5, null] },
      { name: "change_pct", type: "f64", values: [0.052, null] },
      { name: "volume", type: "f64", values: [3_400_000, null] },
      { name: "market_cap", type: "f64", values: [2_100_000_000, null] },
      { name: "currency", type: "utf8", values: ["USD", null] },
    ],
    live("yahoo", true),
  );

/** The unified board (PRED): one Polymarket and one Kalshi row, per-venue status blocks. */
function boardBuffer(kalshiOn: boolean): ArrayBuffer {
  const venues = [
    { state: "live", reason: null, source: "polymarket", personal_use: true, known_at_ms: NOW_MS, refreshing: false },
    kalshiOn
      ? { state: "live", reason: null, source: "kalshi", personal_use: true, known_at_ms: NOW_MS, refreshing: false }
      : { state: "unavailable", reason: "NO_SOURCE", source: "kalshi", personal_use: true, known_at_ms: null, refreshing: false },
  ];
  const n = kalshiOn ? 2 : 1;
  const take = <T,>(xs: T[]): T[] => xs.slice(0, n);
  return encodeTable(
    [
      { name: "event_id", type: "utf8", values: take(["E1", "KE1"]) },
      { name: "event_title", type: "utf8", values: take(["Test election", "Test rate decision"]) },
      { name: "market_id", type: "utf8", values: take(["M1", "M1"]) },
      { name: "outcome", type: "utf8", values: take(["Candidate A", "Hold"]) },
      { name: "category", type: "utf8", values: take(["POLITICS", "FED"]) },
      { name: "probability", type: "f64", values: take([0.61, 0.3]) },
      { name: "bid", type: "f64", values: take([0.6, 0.29]) },
      { name: "ask", type: "f64", values: take([0.62, 0.31]) },
      { name: "last", type: "f64", values: take([0.61, 0.3]) },
      { name: "change_24h", type: "f64", values: take([0.01, -0.02]) },
      { name: "volume", type: "f64", values: take([900_000, 40_000]) },
      { name: "volume_24h", type: "f64", values: take([50_000, 100_000]) },
      { name: "liquidity", type: "f64", values: take([10_000, null]) },
      { name: "open_interest", type: "f64", values: take([null, 5_000]) },
      { name: "close_ms", type: "f64", values: take([NOW_MS + 86_400_000, NOW_MS + 86_400_000]) },
      { name: "url", type: "utf8", values: take([null, null]) },
      { name: "book_key", type: "utf8", values: take(["TOKA", "KXTEST-H"]) },
      { name: "venue", type: "utf8", values: take(["polymarket", "kalshi"]) },
      { name: "volume_unit", type: "utf8", values: take(["usd", "contracts"]) },
      { name: "volume_24h_usd", type: "f64", values: take([50_000, 30_000]) },
    ],
    status({ state: "live", reason: null, source: kalshiOn ? "polymarket+kalshi" : "polymarket", personal_use: true, known_at_ms: NOW_MS, refreshing: false, venue: "all", view: "markets", category: "TOP", venues }),
  );
}

const serveAll = (q: Query): ArrayBuffer => {
  switch (q.dataset) {
    case "pred.markets":
      return marketsBuffer(q.key);
    case "pred.book":
      return bookBuffer();
    case "pred.history":
      return historyBuffer();
    case "halt.list":
      return haltsBuffer();
    case "ipo.calendar":
      return ipoBuffer();
    case "trend.list":
      return trendBuffer();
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
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
function mount(ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}
const text = (): string => host.textContent ?? "";

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("registrations and decoders", () => {
  it("registers the batch-G codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["KALSHI", "POLY", "PRED", "IPO", "HALT", "TREND"]);
  });

  it("decodes markets, book, history and halts; missing numbers stay null", () => {
    const m = decodePredMarkets(marketsBuffer("polymarket"));
    expect(m.markets).toHaveLength(2);
    expect(m.volumeUnit).toBe("usd");
    expect(m.markets[1]?.last).toBeNull();
    const b = decodePredBook(bookBuffer());
    expect(b.bids.map((l) => l.price)).toEqual([0.42, 0.41]);
    expect(b.asks).toHaveLength(1);
    expect(decodePredHistory(historyBuffer()).points[0]?.probability).toBe(0.38);
    const h = decodeHalts(haltsBuffer());
    expect(h.rows[0]?.symbol).toBe("TSTA");
    expect(haltReasonText("LUDP")).toContain("LULD");
    expect(haltReasonText("ZZZ")).toBe("ZZZ");
    expect(probText(0.425)).toBe("42.5%");
    expect(ptsText(null)).toBe("—");
  });
});

describe("KALSHI / POLY", () => {
  it("POLY lists a category, selects the first outcome and shows its book and history", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "POLY", { modifier: "FED" }));
    await settle();
    const list = hub.queries.find((q) => q.dataset === "pred.markets");
    expect(list?.key).toBe("polymarket");
    expect(list?.params["category"]).toBe("FED");
    expect(text()).toContain("Test central bank decision");
    expect(text()).toContain("42.5%");
    expect(hub.queries.find((q) => q.dataset === "pred.book")?.key).toBe("polymarket:TOKCUT");
    expect(hub.queries.find((q) => q.dataset === "pred.history")?.params["range"]).toBe("1M");
    expect(text()).toContain("YES bid");
    expect(host.querySelector(".evt-history__line")).not.toBeNull();
    expect(text()).toContain("Personal use");
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("KALSHI with personal use off says why and asks nothing else", async () => {
    const hub = hubOf((q) => (q.dataset === "pred.markets" ? encodeTable([{ name: "market_id", type: "utf8", values: [] }], off("kalshi")) : serveAll(q)));
    const w = mount(ctxOf(hub, "KALSHI"));
    await settle();
    expect(text()).toContain("Kalshi is off.");
    expect(text()).toContain("Nothing from Kalshi is ever stored");
    expect(hub.queries.every((q) => q.dataset === "pred.markets")).toBe(true);
    w.unmount();
  });

  it("KALSHI labels its rows display only", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "KALSHI"));
    await settle();
    expect(text()).toContain("Display only · never stored");
    expect(hub.queries.find((q) => q.dataset === "pred.book")?.key).toBe("kalshi:TOKCUT");
    w.unmount();
  });
});

describe("PRED (SPEC-0036)", () => {
  it("lists both venues with a Venue column and reads each row's book from its own venue", async () => {
    const hub = hubOf((q) => (q.dataset === "pred.markets" ? boardBuffer(true) : serveAll(q)));
    const w = mount(ctxOf(hub, "PRED"));
    await settle();
    const list = hub.queries.find((q) => q.dataset === "pred.markets");
    expect(list?.key).toBe("all");
    expect(list?.params["category"]).toBe("TOP");
    expect(text()).toContain("Venue");
    expect(text()).toContain("Polymarket");
    expect(text()).toContain("Kalshi");
    expect(text()).toContain("Vol 24h $");
    expect(text()).toContain("Kalshi: display only · never stored");
    // The first row (Polymarket) is selected: its book comes from Polymarket.
    expect(hub.queries.find((q) => q.dataset === "pred.book")?.key).toBe("polymarket:TOKA");
    // Same market id on both venues: rows stay distinct.
    expect(decodePredMarkets(boardBuffer(true)).markets.map((m) => m.venue)).toEqual(["polymarket", "kalshi"]);
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("states Kalshi off without hiding Polymarket", async () => {
    const hub = hubOf((q) => (q.dataset === "pred.markets" ? boardBuffer(false) : serveAll(q)));
    const w = mount(ctxOf(hub, "PRED"));
    await settle();
    expect(text()).toContain("Candidate A");
    expect(text()).toContain("Kalshi off (personal use)");
    expect(text()).not.toContain("never stored");
    expect(hub.queries.every((q) => !q.key.startsWith("kalshi:"))).toBe(true);
    w.unmount();
  });
});

describe("IPO / HALT / TREND", () => {
  it("IPO shows upcoming deals by default with their range", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "IPO"));
    await settle();
    expect(hub.queries[0]?.key).toBe("*");
    expect(text()).toContain("New Test Co");
    expect(text()).toContain("14.00-16.00");
    expect(text()).not.toContain("Old Test Co");
    w.unmount();
  });

  it("HALT lists halts newest first with reasons in words, from the official feed", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "HALT"));
    await settle();
    expect(text()).toContain("Volatility pause (LULD)");
    expect(text()).toContain("News pending (T1)");
    expect(text()).toContain("1 not yet resumed");
    expect(text()).not.toContain("Personal use");
    w.unmount();
  });

  it("TREND shows ranked tickers and — for a ticker without a quote", async () => {
    const hub = hubOf(serveAll);
    const w = mount(ctxOf(hub, "TREND"));
    await settle();
    expect(text()).toContain("TSTA");
    expect(text()).toContain("+5.20");
    expect(text()).toContain("—");
    w.unmount();
  });

  it("TREND with personal use off says so", async () => {
    const hub = hubOf(() => encodeTable([{ name: "symbol", type: "utf8", values: [] }], off("yahoo")));
    const w = mount(ctxOf(hub, "TREND"));
    await settle();
    expect(text()).toContain("No source for trending tickers.");
    w.unmount();
  });
});
