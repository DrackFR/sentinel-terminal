// @vitest-environment jsdom
// DES review round 2 (PR #92): mkt.session_ref refresh on an exchange-local day change (F3), the
// price card's per-load clock (F4), compact derived amounts with the exact value in the tooltip,
// PNG export never 0 bytes, and keyboard-reachable D5 provenance tooltips.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { lwc } from "./helpers/fake-lwc";
import type { ArrowQueryRequest, DataHubClient, OhlcvArrowQuery, WidgetMountContext } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import type { ExportFormat, ExportResult, PanelHost } from "../../../ui";
import { visibleTooltip } from "../../../ui/Tooltip";
import { encodeQuotes, encodeRows } from "../data/arrow";
import { DATASET_SCHEMAS, DATASET_SESSION_REF } from "../data/datasets";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { demoDataset, demoOhlcv, demoQuote, demoSessionRefRow } from "../data/fixtures";
import type { FreshnessMeta } from "../data/types";
import { exchangeDay, mountDes } from "../des";
import type { DesHandle } from "../des";
import { deriveRows, fmtAmount, fmtExactAmount } from "../des/derive";
import { snapshotByField } from "../data/datasets";
import type { SnapshotRow } from "../data/datasets";

const NVDA = demoSecurityBySymbol("NVDA") ?? (() => {
  throw new Error("demo NVDA missing");
})();
const NY = "America/New_York";
const DAY_MS = 86_400_000;

// ------------------------------------------------------------------------------------------ fakes

interface RealHub {
  readonly hub: DataHubClient;
  readonly queries: ArrowQueryRequest[];
  sessionQueries(): Extract<ArrowQueryRequest, { kind: "dataset" }>[];
  ohlcvQueries(): OhlcvArrowQuery[];
  emitQuote(last: number): void;
}

interface RealHubOptions {
  /** prev_close served by the n-th (0-based) mkt.session_ref request. */
  readonly prevClose?: (n: number) => number;
  /** Hold the n-th mkt.session_ref request until `release()` (overlap guard test). */
  readonly holdSession?: (n: number) => boolean;
  /** Reject every non-Raw OHLCV mode; `onReject` runs before the rejection. */
  readonly rejectAdjusted?: { readonly onReject: () => void };
}

/** A real (non-mock) hub double: non-empty Arrow results, a live quote topic it drives by hand. */
function realHub(o: RealHubOptions = {}): RealHub & { release(): void } {
  const queries: ArrowQueryRequest[] = [];
  let quoteCb: ((b: ArrayBuffer, m: FreshnessMeta) => void) | null = null;
  let sessionN = 0;
  const held: (() => void)[] = [];
  const hub: DataHubClient = {
    async subscribeTopic(_topic, cb) {
      quoteCb = cb;
      return async () => {
        quoteCb = null;
      };
    },
    async queryArrowBatch(r) {
      queries.push(r);
      if (r.kind === "ohlcv") {
        if (o.rejectAdjusted !== undefined && r.mode !== "Raw") {
          o.rejectAdjusted.onReject();
          throw { kind: "adjustment_unavailable", detail: { mode: r.mode } };
        }
        return demoOhlcv(r.figi, r.interval ?? "1d", { startNs: r.startNs, endNs: r.endNs });
      }
      if (r.kind === "dataset" && r.dataset === DATASET_SESSION_REF) {
        const n = sessionN++;
        const row = { ...demoSessionRefRow(NVDA.figi, NVDA.symbol), prev_close: o.prevClose?.(n) ?? 200 };
        const buf = encodeRows(DATASET_SCHEMAS[DATASET_SESSION_REF], [row]);
        if (o.holdSession?.(n) === true) await new Promise<void>((res) => held.push(res));
        return buf;
      }
      if (r.kind === "dataset") {
        const buf = demoDataset(r.dataset, r.key, r.params, r.asOfUtc);
        if (buf === null) throw { kind: "not_ready", detail: { component: "fetch_dataset_arrow" } };
        return buf;
      }
      throw new Error("unsupported");
    },
    async executeControlCommand<T>(): Promise<T> {
      throw new Error("not supported");
    },
  };
  return {
    hub,
    queries,
    sessionQueries: () => queries.filter((q): q is Extract<ArrowQueryRequest, { kind: "dataset" }> => q.kind === "dataset" && q.dataset === DATASET_SESSION_REF),
    ohlcvQueries: () => queries.filter((q): q is OhlcvArrowQuery => q.kind === "ohlcv"),
    emitQuote(last) {
      const tsMs = Date.now();
      quoteCb?.(encodeQuotes([demoQuote(NVDA.figi, tsMs, { last })]), { code: "A", sourceProvider: "datahub", updatedAtUtc: new Date(tsMs).toISOString() });
    },
    release() {
      for (const r of held.splice(0)) r();
    },
  };
}

function makeCtx(hub: DataHubClient, over: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "DES",
    invokedCode: "DES",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: NVDA.figi,
    symbolDisplay: NVDA.symbol,
    ...over,
  };
}

function fakeHost(el: HTMLElement): { exportHandler(): ((f: ExportFormat) => Promise<ExportResult>) | undefined } {
  let handler: ((f: ExportFormat) => Promise<ExportResult>) | undefined;
  const host: PanelHost = {
    panelId: "p1",
    initialFunctionTab: undefined,
    setFunctionTabs: vi.fn(),
    setActiveFunctionTab: vi.fn(),
    clearFunctionTabs: vi.fn(),
    setExportHandler: vi.fn((h: ((f: ExportFormat) => Promise<ExportResult>) | undefined) => {
      handler = h;
    }),
    setSettingsRenderer: vi.fn(),
    setHelp: vi.fn(),
    setTitleSuffix: vi.fn(),
    setDemoData: vi.fn(),
    setBusy: vi.fn(),
    setRefreshHandler: vi.fn(),
  };
  registerPanelHost(el, host);
  return { exportHandler: () => handler };
}

let rafQueue = new Map<number, FrameRequestCallback>();
let rafId = 0;
function runFrames(): void {
  const cbs = [...rafQueue.values()];
  rafQueue.clear();
  for (const cb of cbs) cb(0);
}

let container: HTMLElement;
const handles: DesHandle[] = [];
function mount(ctx: WidgetMountContext): DesHandle {
  const h = mountDes(container, ctx);
  handles.push(h);
  return h;
}

function freeze(on: boolean): void {
  window.history.replaceState(null, "", on ? "/?freeze=1" : "/");
}

const q = <T extends Element = HTMLElement>(sel: string): T => {
  const el = container.querySelector<T>(sel);
  if (el === null) throw new Error(`missing ${sel}`);
  return el;
};

function statsValue(label: string): HTMLElement {
  const dt = [...container.querySelectorAll<HTMLElement>('[data-region="stats"] .ui-kv__key')].find((k) => k.textContent === label);
  const v = dt?.nextElementSibling?.querySelector<HTMLElement>(".des-v");
  if (v === undefined || v === null) throw new Error(`stats row ${label} missing`);
  return v;
}

function useClock(iso: string): void {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  vi.setSystemTime(new Date(iso));
}

async function mountReady(ctx: WidgetMountContext): Promise<DesHandle> {
  const h = mount(ctx);
  await vi.advanceTimersByTimeAsync(0);
  await h.ready;
  await vi.advanceTimersByTimeAsync(0);
  runFrames();
  return h;
}

beforeEach(() => {
  freeze(false);
  lwc.reset();
  rafQueue = new Map();
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    rafId++;
    rafQueue.set(rafId, cb);
    return rafId;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    rafQueue.delete(id);
  });
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  container.remove();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.restoreAllMocks();
  freeze(false);
});

// ------------------------------------------------------------------------------------------ F3

describe("DES mkt.session_ref follows the exchange-local day (review F3)", () => {
  // 23:58 in New York on 2026-12-07 (04:58 UTC on the 8th).
  const BEFORE_MIDNIGHT_NY = "2026-12-08T04:58:00Z";

  it("exchangeDay is the calendar day in the exchange zone", () => {
    expect(exchangeDay(Date.parse(BEFORE_MIDNIGHT_NY), NY)).toBe("2026-12-07");
    expect(exchangeDay(Date.parse(BEFORE_MIDNIGHT_NY), "UTC")).toBe("2026-12-08");
    expect(exchangeDay(Date.parse(BEFORE_MIDNIGHT_NY), "Not/AZone")).toBe("2026-12-08");
  });

  it("asks mkt.session_ref again, as of the new now, once the exchange-local day changes (prev close updates the strip)", async () => {
    useClock(BEFORE_MIDNIGHT_NY);
    const fake = realHub({ prevClose: (n) => (n === 0 ? 200 : 100) });
    await mountReady(makeCtx(fake.hub));
    expect(fake.sessionQueries()).toHaveLength(1);
    expect(fake.sessionQueries()[0]?.asOfUtc).toBe("2026-12-08T04:58:00.000Z");
    fake.emitQuote(210);
    runFrames();
    expect(q(".des-strip__chg").textContent).toContain("10.00");

    // Still 2026-12-07 in New York (the strip goes silent meanwhile: the day check still runs).
    await vi.advanceTimersByTimeAsync(90_000);
    expect(q(".des-strip").classList.contains("is-silent")).toBe(true);
    expect(fake.sessionQueries()).toHaveLength(1);

    // Cross midnight in New York.
    await vi.advanceTimersByTimeAsync(60_000);
    expect(exchangeDay(Date.now(), NY)).toBe("2026-12-08");
    const asked = fake.sessionQueries();
    expect(asked).toHaveLength(2);
    const asOf = Date.parse(asked[1]?.asOfUtc ?? "");
    expect(exchangeDay(asOf, NY)).toBe("2026-12-08");
    expect(asOf).toBeGreaterThanOrEqual(Date.parse("2026-12-08T05:00:00Z"));
    expect(asOf).toBeLessThanOrEqual(Date.now());
    runFrames();
    expect(q(".des-strip__chg").textContent).toContain("110.00");

    // Same day afterwards: no further requests.
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(fake.sessionQueries()).toHaveLength(2);
  });

  it("does not poll while hidden and refreshes on setVisible(true) after the day changed", async () => {
    useClock(BEFORE_MIDNIGHT_NY);
    const fake = realHub();
    const h = await mountReady(makeCtx(fake.hub));
    h.setVisible(false);
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    expect(fake.sessionQueries()).toHaveLength(1);
    h.setVisible(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(fake.sessionQueries()).toHaveLength(2);
    expect(exchangeDay(Date.parse(fake.sessionQueries()[1]?.asOfUtc ?? ""), NY)).toBe("2026-12-08");
  });

  it("never overlaps session_ref loads while one is in flight", async () => {
    useClock(BEFORE_MIDNIGHT_NY);
    const fake = realHub({ holdSession: (n) => n === 1 });
    const h = await mountReady(makeCtx(fake.hub));
    await vi.advanceTimersByTimeAsync(3 * 60_000); // crosses midnight; request #2 is held
    expect(fake.sessionQueries()).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(60_000);
    h.setVisible(false);
    h.setVisible(true);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(fake.sessionQueries()).toHaveLength(2);
    fake.release();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(fake.sessionQueries()).toHaveLength(2);
  });

  it("a frozen demo mount asks once (the demo instant never moves)", async () => {
    freeze(true);
    useClock(BEFORE_MIDNIGHT_NY);
    const fake = realHub();
    await mountReady(makeCtx(fake.hub));
    await vi.advanceTimersByTimeAsync(5 * 60_000); // the system clock crosses midnight in New York
    expect(fake.sessionQueries()).toHaveLength(1);
  });
});

// ------------------------------------------------------------------------------------------ F4

describe("DES price card reads the clock per load (review F4)", () => {
  it("Intraday clicked later asks for the window ending at the new now", async () => {
    useClock("2026-12-07T15:00:00Z");
    const fake = realHub();
    await mountReady(makeCtx(fake.hub));
    const first = fake.ohlcvQueries()[0];
    expect(first?.endNs).toBe(BigInt(Date.parse("2026-12-07T15:00:00Z")) * 1_000_000n);

    const later = Date.parse("2026-12-09T15:30:00Z");
    vi.setSystemTime(later);
    const btn = [...container.querySelectorAll<HTMLButtonElement>('[data-region="price"] .ui-seg__item')].find((b) => b.textContent === "Intraday");
    if (btn === undefined) throw new Error("no Intraday button");
    btn.click();
    await vi.advanceTimersByTimeAsync(0);
    const intraday = fake.ohlcvQueries().find((r) => r.interval === "1m");
    expect(intraday?.endNs).toBe(BigInt(later) * 1_000_000n);
    expect(intraday?.asOfUtc).toBe(new Date(later).toISOString());
    expect(intraday?.startNs).toBe(BigInt(later - 7 * DAY_MS) * 1_000_000n);
  });

  it("the adjustment-rejection retry asks for the same window even when the clock moved", async () => {
    useClock("2026-12-07T15:00:00Z");
    const fake = realHub({ rejectAdjusted: { onReject: () => vi.setSystemTime(Date.now() + 90_000) } });
    await mountReady(makeCtx(fake.hub));
    const [adj, raw] = fake.ohlcvQueries();
    expect(adj?.mode).toBe("SplitAdjusted");
    expect(raw?.mode).toBe("Raw");
    expect(raw?.endNs).toBe(adj?.endNs);
    expect(raw?.startNs).toBe(adj?.startNs);
    expect(raw?.asOfUtc).toBe(adj?.asOfUtc);
  });
});

// ------------------------------------------------------------------------------------------ amounts

describe("DES derived amounts are compact with the exact value in the tooltip", () => {
  const snap = (field: string, value: number, unit: string): SnapshotRow => ({ figi: NVDA.figi, field, value, text: null, unit, formula: null, source: "demo", knownAtUtc: "2026-12-04T00:00:00Z" });

  it("fmtAmount uses two decimals and the next unit when rounding reaches 1,000", () => {
    expect(fmtAmount(5_075_200_000_000)).toBe("5.08T");
    expect(fmtAmount(23_450_000)).toBe("23.45M");
    expect(fmtAmount(999_996)).toBe("1.00M");
    expect(fmtAmount(-1_500_000_000)).toBe("−1.50B");
    expect(fmtAmount(950)).toBe("950");
    expect(fmtExactAmount(5_075_200_000_000)).toBe("5,075,200,000,000");
    expect(fmtExactAmount(-23_450_000.5)).toBe("−23,450,000.5");
  });

  it("Market Cap and EV show the compact form, the tooltip the exact amount", () => {
    const rows = deriveRows(
      { value: 208, ccy: "USD", source: "demo", label: "live quote", knownAtUtc: "2026-12-07T15:45:01Z" },
      snapshotByField([snap("shares_out", 24_400_000_000, "shares"), snap("net_debt", -10_000_000_000, "USD")]),
    );
    expect(rows.market_cap.text).toBe("5.08T USD");
    expect(rows.market_cap.tooltip).toContain("Market Cap 5,075,200,000,000 USD");
    expect(rows.ev.text).toBe("5.07T USD");
    expect(rows.ev.tooltip).toContain("EV 5,065,200,000,000 USD");
  });

  it("the Stats card never shows the full integer for Market Cap", async () => {
    freeze(true);
    useClock("2026-12-07T15:45:01Z");
    await mountReady(makeCtx(realHub().hub));
    const mcap = statsValue("Market Cap");
    expect(mcap.textContent).toMatch(/^\d{1,3}\.\d{2}[KMBT] USD$/);
    expect(mcap.dataset["provenance"]).toMatch(/Market Cap \d{1,3}(,\d{3})+ USD/);
  });
});

// ------------------------------------------------------------------------------------------ PNG

describe("DES PNG export never yields a 0-byte PNG", () => {
  /** Mounts DES on a host, patches the chart capture and returns the Options -> Export PNG call. */
  async function pngExporter(patch: () => HTMLCanvasElement): Promise<() => Promise<ExportResult>> {
    freeze(true);
    const host = fakeHost(container);
    const h = mount(makeCtx(realHub().hub));
    await h.ready;
    const chart = lwc.liveCharts()[0];
    if (chart === undefined) throw new Error("no chart");
    vi.spyOn(chart, "takeScreenshot").mockImplementation(patch);
    const handler = host.exportHandler();
    if (handler === undefined) throw new Error("no export handler");
    return () => handler("png");
  }

  const canvasYielding = (blob: Blob | null): HTMLCanvasElement => {
    const c = document.createElement("canvas");
    Object.defineProperty(c, "toBlob", { value: (cb: (b: Blob | null) => void) => cb(blob) });
    return c;
  };

  it("rejects when the capture yields an empty blob", async () => {
    const run = await pngExporter(() => canvasYielding(new Blob([], { type: "image/png" })));
    await expect(run()).rejects.toThrow("price chart capture failed");
  });

  it("rejects when the capture yields no blob", async () => {
    const run = await pngExporter(() => canvasYielding(null));
    await expect(run()).rejects.toThrow("price chart capture failed");
  });

  it("rejects when takeScreenshot throws", async () => {
    const run = await pngExporter(() => {
      throw new Error("canvas lost");
    });
    await expect(run()).rejects.toThrow("price chart capture failed");
  });
});

// ------------------------------------------------------------------------------------------ focus

describe("DES provenance tooltips are keyboard reachable (review nit F3)", () => {
  it("rail and Stats values join the tab order; focus opens the provenance tooltip; ↑/↓ still scroll", async () => {
    freeze(true);
    const h = mount(makeCtx(realHub().hub));
    await h.ready;
    await new Promise((r) => setTimeout(r, 0));
    runFrames();
    const beta = q('[data-region="rail"] [data-row="beta"]');
    const ptb = q('[data-region="rail"] [data-row="p_book"]');
    const mcap = statsValue("Market Cap");
    for (const el of [beta, ptb, mcap]) expect(el.tabIndex).toBe(0);

    mcap.focus();
    expect(document.activeElement).toBe(mcap);
    await new Promise((r) => setTimeout(r, 450));
    expect(visibleTooltip()).toBe(mcap.dataset["provenance"]);
    mcap.blur();
    expect(visibleTooltip()).toBeUndefined();

    // Arrow keys from a focused value scroll the main column as before.
    const main = q(".des__main");
    let top = 0;
    Object.defineProperty(main, "scrollTop", {
      configurable: true,
      get: () => top,
      set: (v: number) => {
        top = v;
      },
    });
    ptb.focus();
    const down = new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true });
    ptb.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    expect(top).toBe(40);
    const up = new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true, cancelable: true });
    ptb.dispatchEvent(up);
    expect(up.defaultPrevented).toBe(true);
    expect(top).toBe(0);
    expect(document.activeElement).toBe(ptb);
  });
});
