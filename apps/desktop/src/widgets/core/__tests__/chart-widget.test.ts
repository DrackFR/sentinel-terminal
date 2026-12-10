// @vitest-environment jsdom
// G / GIP / GIP5 chart widget (SPEC-0008 §4.4, §4.6 A3.5, §7 "G", "G top bar", "C2 interval rejection",
// "Missing values", "Indicators", "Chart colours and theme", "setVisible(false)", 20-cycle leaks).
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../chart/drawings/layer", async () => ({ createDrawingLayer: (await import("./helpers/chart-harness")).createStubLayer }));

import { Schema, Table, tableFromIPC, tableToIPC } from "apache-arrow";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { registerPanelHost } from "../../../ui";
import { encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { CSV_HEADER } from "../chart/core/csv";
import { resampleBars } from "../chart/core/resample";
import { lastPriceRole } from "../chart/core/series";
import type { Bars } from "../chart/core/types";
import { linkHub } from "../chart/link/hub";
import { THEME_CHANGE_EVENT, THEME_UNAVAILABLE_TEXT } from "../chart/theme";
import { ADJUSTMENT_LABELS, CHART_RANGES, SAVE_MENU_LABELS } from "../chart/toolbar/top-bar";
import {
  ADJUSTMENT_UNAVAILABLE_LEAD,
  INTRADAY_OFF_LEAD,
  INTRADAY_RETRY_MS,
  LINK_NS,
  LINK_TOGGLE_LABEL,
  NO_SECURITY_LEAD,
  QUOTE_SILENCE_MS,
  SNAPSHOT_COPIED_LEAD,
  SNAPSHOT_CONFIRM_MS,
  lastSessions,
  mountChart,
} from "../chart/widget";
import type { ChartHandle } from "../chart/widget";
import { encodeQuotes } from "../data/arrow";
import type { QuoteRow } from "../data/arrow";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { demoOhlcvBars } from "../data/fixtures";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import {
  DAY,
  TOKENS,
  clearRoot,
  fakeHost,
  fakeHub,
  makeCtx,
  setTokens,
  settle,
  stubLayers,
  stubRaf,
  weekdayBars,
} from "./helpers/chart-harness";
import type { FakeHub, RafQueue } from "./helpers/chart-harness";
import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";
import type { FakeChart, FakeSeries } from "./helpers/fake-lwc";

const AVGO = demoSecurityBySymbol("AVGO");
if (AVGO === undefined) throw new Error("demo directory lost AVGO");
const FIGI = AVGO.figi;
const NY_ZONE = "America/New_York";

const suiteColours: string[] = [];
let raf: RafQueue;
let container: HTMLElement;
const handles: ChartHandle[] = [];

function mount(hub: FakeHub, o: Parameters<typeof makeCtx>[1] = {}, el: HTMLElement = container): { handle: ChartHandle; ctx: ReturnType<typeof makeCtx> } {
  const ctx = makeCtx(hub, { figi: FIGI, symbol: "AVGO", ...o });
  const handle = mountChart(el, ctx);
  handles.push(handle);
  return { handle, ctx };
}

function demoHub(): FakeHub {
  return fakeHub(() => new ArrayBuffer(0));
}

function realHub(bars: Bars): FakeHub {
  return fakeHub(() => encodeOhlcvArrow(bars));
}

function chartOf(i = 0): FakeChart {
  const c = lwc.liveCharts()[i];
  if (c === undefined) throw new Error(`no live chart ${i}`);
  return c;
}

function mainSeries(c: FakeChart = chartOf()): FakeSeries {
  const s = c.series.find((x) => !x.removed && x.paneIndex === 0 && ["Candlestick", "Bar", "Line", "Area", "Baseline"].includes(x.type) && x.priceLines.length > 0);
  if (s === undefined) throw new Error("no main series");
  return s;
}

function uiLayer(): HTMLElement {
  return document.getElementById("ui-layer") ?? document.body;
}

function menuLabels(): string[] {
  return [...uiLayer().querySelectorAll(".ui-menu__item .ui-menu__text")].map((e) => e.textContent ?? "");
}

function closePopovers(): void {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
}

function statementTexts(root: HTMLElement = container): string[] {
  return [...root.querySelectorAll(".chart-statements .ui-statement")].map((e) => e.textContent ?? "");
}

function topButton(label: string, root: HTMLElement = container): HTMLButtonElement {
  const b = [...root.querySelectorAll<HTMLButtonElement>(".chart-topbar button")].find(
    (x) => x.getAttribute("aria-label") === label || x.textContent?.trim() === label,
  );
  if (b === undefined) throw new Error(`no top-bar button ${label}`);
  return b;
}

function quoteRow(tsMs: number, last: number, volume = Number.NaN): QuoteRow {
  return { figi: FIGI, tsNs: tsMs * 1e6, bid: last - 0.01, ask: last + 0.01, last, bidSize: 1, askSize: 1, volume };
}

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
  stubLayers.length = 0;
  raf = stubRaf();
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  closePopovers();
  suiteColours.push(...lwc.colorsPassed());
  container.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  clearRoot();
});

afterAll(() => {
  clearRoot();
});

// ------------------------------------------------------------------------------------------------

describe("G on the DEMO adapter (§4.4, §4.6)", () => {
  it("mounts: Demo data, title suffix, export formats, attributionLogo false, history query without interval", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const hub = demoHub();
    const { ctx } = mount(hub);
    await settle();
    expect(host.demo).toBe(true);
    expect(host.suffix).toBe("1D · Split adj.");
    const exp = host.calls.find((c) => c.method === "setExportHandler");
    expect(exp?.args[1]).toEqual(["png", "csv"]);
    expect(host.help?.sections?.map((s) => s.title)).toEqual(["Drawing tools", "Keys"]);
    const create = lwc.calls.find((c) => c.method === "createChart");
    expect((create?.args[0] as { layout: { attributionLogo: boolean } }).layout.attributionLogo).toBe(false);
    // autoSize grows the plot after the first layout: the selected range must survive that resize.
    expect((create?.args[0] as { timeScale: { lockVisibleTimeRangeOnResize: boolean } }).timeScale.lockVisibleTimeRangeOnResize).toBe(true);
    expect(hub.queries).toHaveLength(1);
    expect(hub.queries[0]?.interval).toBeUndefined();
    expect(hub.queries[0]?.mode).toBe("SplitAdjusted");
    const last = ctx.freshness[ctx.freshness.length - 1];
    expect(last?.code).toBe("*");
    expect(last?.sourceProvider).toBe("demo");
    const expected = demoOhlcvBars(FIGI, "1d", { symbol: "AVGO" });
    expect(mainSeries().data).toHaveLength(expected.length);
    expect(stubLayers[0]?.log).toContain(`setContext:${FIGI}|D|SplitAdjusted`);
  });

  it("the top bar is exactly the §4.4 list, left to right", async () => {
    mount(demoHub());
    await settle();
    const bar = container.querySelector(".chart-topbar");
    expect(bar).not.toBeNull();
    const parts = [...(bar?.querySelectorAll(".ui-select, .ui-btn, .ui-seg") ?? [])].map((e) =>
      e.classList.contains("ui-seg") ? `seg:${[...e.querySelectorAll("button")].map((b) => b.textContent).join(" ")}` : e.textContent?.trim() || e.getAttribute("aria-label"),
    );
    expect(parts).toEqual([
      "D",
      "Candles",
      "ƒx Indicators",
      "Undo drawing",
      "Redo drawing",
      `seg:${CHART_RANGES.join(" ")}`,
      "Split adj.",
      "Save",
      "Fullscreen",
      "Snapshot PNG",
    ]);
    expect(container.querySelector(".chart-topbar__interval")?.textContent).toBe("D");
    expect(container.querySelector(".chart-topbar__adjustment")?.textContent).toBe(ADJUSTMENT_LABELS.SplitAdjusted);
    expect(container.querySelector(".chart-topbar__range .is-on")?.textContent).toBe("1Y");
  });

  it("last-price tag: dotted line, fill --up/--down by the last bar's direction, --bg text", async () => {
    mount(demoHub());
    await settle();
    const s = mainSeries();
    const line = s.priceLines[0];
    const role = lastPriceRole(demoOhlcvBars(FIGI, "1d", { symbol: "AVGO" }));
    const fill = role === "up" ? TOKENS.up : TOKENS.down;
    expect(line?.opts["axisLabelVisible"]).toBe(true);
    expect(line?.opts["lineStyle"]).toBe(1);
    expect(line?.opts["axisLabelColor"]).toBe(fill);
    expect(line?.opts["color"]).toBe(fill);
    expect(line?.opts["axisLabelTextColor"]).toBe(TOKENS.bg);
    // Volume (own pane) carries its own last-value tag.
    const vol = chartOf().series.find((x) => x.type === "Histogram" && !x.removed);
    expect(vol?.paneIndex).toBe(1);
    expect(vol?.opts["lastValueVisible"]).toBe(true);
  });

  it("no security → EmptyState statement, no chart", () => {
    const hub = demoHub();
    const ctx = makeCtx(hub, {});
    handles.push(mountChart(container, ctx));
    expect(container.textContent).toContain(NO_SECURITY_LEAD);
    expect(lwc.liveCharts()).toHaveLength(0);
  });
});

describe("G top bar controls (§7 'G top bar')", () => {
  it("interval Select switches interval and reloads (W from the hub while C2 is available)", async () => {
    const hub = realHub(weekdayBars(400, Date.UTC(2024, 0, 1) / 1000));
    mount(hub);
    await settle();
    (container.querySelector(".chart-topbar__interval") as HTMLElement).click();
    const opts = [...uiLayer().querySelectorAll(".ui-listbox__item")].map((e) => e.textContent);
    expect(opts).toEqual(["1m", "5m", "15m", "30m", "1h", "4h", "D", "W", "M"]);
    (uiLayer().querySelector('.ui-listbox__item[data-value="W"]') as HTMLElement).click();
    await settle();
    expect(hub.queries[hub.queries.length - 1]?.interval).toBe("1w");
  });

  it("chart type Menu: the 7 types in order; switching rebuilds the main series and rebinds the drawing layer", async () => {
    mount(demoHub());
    await settle();
    topButton("Candles").click();
    expect(menuLabels()).toEqual(["Candles", "Bars", "Hollow candles", "Line", "Area", "Baseline", "Heikin-Ashi"]);
    (uiLayer().querySelector('.ui-menu__item[data-id="line"]') as HTMLElement).click();
    const live = chartOf().series.filter((s) => !s.removed && s.paneIndex === 0);
    expect(live.map((s) => s.type)).toContain("Line");
    expect(live.map((s) => s.type)).not.toContain("Candlestick");
    // The same layer (its stacks, magnet, hide-all and tool kept) is rebound to the new series.
    expect(stubLayers).toHaveLength(1);
    expect(stubLayers[0]?.disposed).toBe(false);
    expect(stubLayers[0]?.log).toContain("rebindSeries");
    expect(stubLayers[0]?.series).toBe(mainSeries() as unknown);
    expect(topButton("Line").textContent).toBe("Line");
  });

  it("ƒx Indicators: searchable menu of the 7 indicators; VWAP disabled on D/W/M with its tooltip; SMA/RSI add series", async () => {
    mount(demoHub());
    await settle();
    topButton("ƒx Indicators").click();
    const add = [...uiLayer().querySelectorAll<HTMLElement>(".chart-ind-menu .ui-menu__item")].filter((e) => !(e.dataset["id"] ?? "").startsWith("active:"));
    expect(add.map((e) => e.dataset["id"])).toEqual(["SMA", "EMA", "BB", "VWAP", "Volume", "RSI", "MACD"]);
    const vwap = add.find((e) => e.dataset["id"] === "VWAP");
    expect(vwap?.classList.contains("is-disabled")).toBe(true);
    expect(vwap?.dataset["tip"]).toBe("VWAP needs intraday bars");
    const search = uiLayer().querySelector<HTMLInputElement>(".chart-ind-menu input");
    if (search === null) throw new Error("no search input");
    search.value = "rs";
    search.dispatchEvent(new Event("input"));
    const filtered = [...uiLayer().querySelectorAll<HTMLElement>(".chart-ind-menu .ui-menu__item")].map((e) => e.dataset["id"]);
    expect(filtered).toEqual(["RSI"]);
    (uiLayer().querySelector('.chart-ind-menu .ui-menu__item[data-id="RSI"]') as HTMLElement).click();
    const rsi = chartOf().series.find((s) => s.type === "Line" && !s.removed && s.paneIndex === 2);
    expect(rsi?.opts["color"]).toBe(TOKENS["series-5"]);
    expect(rsi?.priceLines.map((p) => p.opts["price"])).toEqual([70, 30]);
    topButton("ƒx Indicators").click();
    (uiLayer().querySelector('.chart-ind-menu .ui-menu__item[data-id="SMA"]') as HTMLElement).click();
    const sma = chartOf().series.find((s) => s.type === "Line" && !s.removed && s.paneIndex === 0);
    expect(sma?.opts["color"]).toBe(TOKENS["series-1"]);
    // Legend: one line per indicator (Vol, RSI 14, SMA 20).
    const lines = [...container.querySelectorAll(".chart-legend__line .chart-legend__k")].map((e) => e.textContent);
    expect(lines).toEqual(["Vol", "RSI 14", "SMA 20"]);
  });

  it("indicator settings Menu rejects MACD fast ≥ slow with the inline statement", async () => {
    mount(demoHub());
    await settle();
    topButton("ƒx Indicators").click();
    (uiLayer().querySelector('.chart-ind-menu .ui-menu__item[data-id="MACD"]') as HTMLElement).click();
    topButton("ƒx Indicators").click();
    const row = [...uiLayer().querySelectorAll<HTMLElement>(".chart-ind-menu .ui-menu__item")].find((e) => e.textContent?.startsWith("MACD"));
    row?.click();
    const fast = uiLayer().querySelector<HTMLInputElement>('.chart-ind-settings input[data-param="fast"]');
    if (fast === null) throw new Error("no fast input");
    fast.value = "30";
    fast.dispatchEvent(new Event("input"));
    fast.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(uiLayer().querySelector(".chart-ind-settings__msg")?.textContent).toContain("MACD Fast (30) must be less than Slow (26).");
  });

  it("undo ↶ / redo ↷ follow the layer's stacks and call layer.undo / layer.redo", async () => {
    mount(demoHub());
    await settle();
    const layer = stubLayers[0];
    if (layer === undefined) throw new Error("no layer");
    expect(topButton("Undo drawing").disabled).toBe(true);
    layer.undoable = true;
    layer.host.onHistoryChange();
    expect(topButton("Undo drawing").disabled).toBe(false);
    expect(topButton("Redo drawing").disabled).toBe(true);
    topButton("Undo drawing").click();
    expect(layer.log).toContain("undo");
    layer.redoable = true;
    layer.host.onHistoryChange();
    topButton("Redo drawing").click();
    expect(layer.log).toContain("redo");
  });

  it("the panel's Magnet default setting is applied to the drawing layer", async () => {
    const userState = createMemoryUserState([["chart.settings", "panel-1", JSON.stringify({ magnet: "strong" })]]);
    // A real (non-mock) hub: in demo mode user state is the in-memory demo store, never C4 (§4.6).
    mount(realHub(weekdayBars(60, Date.UTC(2024, 0, 1) / 1000)), { userState });
    await settle();
    expect(stubLayers[0]?.log).toContain("magnet:strong");
  });

  it("Save ▾: Save template as… writes chart.templates; Load template validates (clamp + unknown id dropped with a statement)", async () => {
    const userState = createMemoryUserState([
      ["chart.templates", "__index", JSON.stringify(["Wide"])],
      [
        "chart.templates",
        "Wide",
        JSON.stringify({ v: 1, interval: "D", chartType: "Line", adjustment: "SplitAdjusted", indicators: [{ id: "SMA", params: { n: 5000 } }, { id: "FOO", params: {} }] }),
      ],
    ]);
    // A real (non-mock) hub: in demo mode user state is the in-memory demo store, never C4 (§4.6).
    mount(realHub(weekdayBars(60, Date.UTC(2024, 0, 1) / 1000)), { userState });
    await settle();
    topButton("Save").click();
    expect(menuLabels()).toEqual([...SAVE_MENU_LABELS]);
    (uiLayer().querySelector('.ui-menu__item[data-id="load"]') as HTMLElement).click();
    await settle();
    expect(menuLabels()).toEqual(["Wide"]);
    (uiLayer().querySelector('.ui-menu__item[data-id="tpl:Wide"]') as HTMLElement).click();
    await settle();
    const texts = statementTexts().join(" | ");
    expect(texts).toContain('Unknown indicator "FOO" was dropped.');
    expect(texts).toMatch(/1000/);
    const sma = chartOf().series.find((s) => s.type === "Line" && !s.removed && s.paneIndex === 0 && s.priceLines.length === 0);
    expect(sma).toBeDefined();
    expect(mainSeries().type).toBe("Line");
    // Save template as… → new key + index entry.
    topButton("Save").click();
    (uiLayer().querySelector('.ui-menu__item[data-id="save-as"]') as HTMLElement).click();
    const input = uiLayer().querySelector<HTMLInputElement>(".chart-tpl-save input");
    if (input === null) throw new Error("no name input");
    input.value = "Mine";
    input.dispatchEvent(new Event("input"));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    const saved = JSON.parse((await userState.get("chart.templates", "Mine")) ?? "null") as { v: number; chartType: string; indicators: { id: string; params: { n?: number } }[] };
    expect(saved.v).toBe(1);
    expect(saved.chartType).toBe("Line");
    expect(saved.indicators.find((i) => i.id === "SMA")?.params.n).toBe(1000);
    expect(JSON.parse((await userState.get("chart.templates", "__index")) ?? "[]")).toEqual(["Wide", "Mine"]);
  });

  it("fullscreen ⤢: C5 requestMaximize when present, else the Fullscreen API on the widget root", async () => {
    const maximize = vi.fn();
    mount(demoHub(), { requestMaximize: maximize });
    await settle();
    topButton("Fullscreen").click();
    expect(maximize).toHaveBeenCalledTimes(1);
    const other = document.createElement("div");
    document.body.append(other);
    mount(demoHub(), {}, other);
    await settle();
    const root = other.querySelector<HTMLElement>(".chart-widget");
    if (root === null) throw new Error("no root");
    const req = vi.fn(() => Promise.resolve());
    Object.defineProperty(root, "requestFullscreen", { value: req, configurable: true });
    topButton("Fullscreen", other).click();
    expect(req).toHaveBeenCalledTimes(1);
    handles.pop()?.unmount();
    other.remove();
  });

  it("Snapshot PNG: takeScreenshot → non-empty PNG Blob → clipboard ClipboardItem, 2 s confirmation; Alt+S too; Export PNG", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const written: unknown[][] = [];
    class FakeClipboardItem {
      constructor(readonly items: Record<string, Blob>) {}
    }
    vi.stubGlobal("ClipboardItem", FakeClipboardItem);
    Object.defineProperty(navigator, "clipboard", {
      value: { write: (items: unknown[]) => (written.push(items), Promise.resolve()) },
      configurable: true,
    });
    mount(demoHub());
    await settle();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    topButton("Snapshot PNG").click();
    for (let i = 0; i < 10; i++) await Promise.resolve();
    expect(lwc.calls.filter((c) => c.method === "takeScreenshot")).toHaveLength(1);
    const item = written[0]?.[0] as FakeClipboardItem | undefined;
    const blob = item?.items["image/png"];
    expect(blob?.type).toBe("image/png");
    expect(blob?.size ?? 0).toBeGreaterThan(0);
    expect(statementTexts().join(" ")).toContain(SNAPSHOT_COPIED_LEAD);
    vi.advanceTimersByTime(SNAPSHOT_CONFIRM_MS + 1);
    expect(statementTexts().join(" ")).not.toContain(SNAPSHOT_COPIED_LEAD);
    vi.useRealTimers();
    const root = container.querySelector<HTMLElement>(".chart-widget");
    const ev = new KeyboardEvent("keydown", { key: "s", code: "KeyS", altKey: true, bubbles: true, cancelable: true });
    root?.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(lwc.calls.filter((c) => c.method === "takeScreenshot")).toHaveLength(2);
    const png = await host.exportHandler?.("png");
    expect(png?.mime).toBe("image/png");
    expect((png?.data as Blob).size).toBeGreaterThan(0);
  });

  it("AdjustmentUnavailable falls back to Raw with an inline statement", async () => {
    const bars = weekdayBars(300, Date.UTC(2024, 0, 1) / 1000);
    const hub = fakeHub((q) => {
      if (q.mode !== "Raw") throw { kind: "adjustment_unavailable", detail: { mode: q.mode } };
      return encodeOhlcvArrow(bars);
    });
    mount(hub);
    await settle();
    expect(hub.queries.map((q) => q.mode)).toEqual(["SplitAdjusted", "Raw"]);
    expect(statementTexts().join(" ")).toContain(ADJUSTMENT_UNAVAILABLE_LEAD);
    expect(container.querySelector(".chart-topbar__adjustment")?.textContent).toBe("Raw");
    expect(mainSeries().data).toHaveLength(300);
  });
});

describe("C2 interval rejection (A3.5)", () => {
  const rejection = { kind: "not_ready", detail: { component: "fetch_ohlcv_arrow.interval" } };

  it("G offers exactly D, W, M after the rejection, fetches D only and builds W with resampleBars", async () => {
    const daily = weekdayBars(400, Date.UTC(2024, 0, 1) / 1000);
    const hub = fakeHub((q) => {
      if (q.interval !== undefined && q.interval !== "1d") throw rejection;
      return encodeOhlcvArrow(daily);
    });
    mount(hub);
    await settle();
    const sel = container.querySelector<HTMLElement>(".chart-topbar__interval");
    sel?.click();
    (uiLayer().querySelector('.ui-listbox__item[data-value="5m"]') as HTMLElement).click();
    await settle();
    expect(hub.queries.map((q) => q.interval ?? "D")).toEqual(["D", "5m", "D"]);
    expect(sel?.textContent).toBe("D");
    sel?.click();
    expect([...uiLayer().querySelectorAll(".ui-listbox__item")].map((e) => e.textContent)).toEqual(["D", "W", "M"]);
    (uiLayer().querySelector('.ui-listbox__item[data-value="W"]') as HTMLElement).click();
    await settle();
    expect(hub.queries.map((q) => q.interval ?? "D")).toEqual(["D", "5m", "D", "D"]);
    const weeks = resampleBars(daily, "W");
    expect(mainSeries().data).toHaveLength(weeks.length);
    expect((mainSeries().data[0] as { time: number }).time).toBe(weeks.time[0]);
    expect(container.querySelector(".ui-demo-badge")).toBeNull();
  });

  it("an intraday default the source cannot serve falls back to D with D's default range (1Y), not 5D", async () => {
    const userState = createMemoryUserState([["chart.settings", "panel-1", JSON.stringify({ interval: "5m" })]]);
    const hub = fakeHub((q) => {
      if (q.interval !== undefined && q.interval !== "1d") throw rejection;
      return encodeOhlcvArrow(weekdayBars(400, Date.UTC(2024, 0, 1) / 1000));
    });
    mount(hub, { userState });
    await settle();
    expect(container.querySelector(".chart-topbar__interval")?.textContent).toBe("D");
    expect(container.querySelector(".chart-topbar__range .is-on")?.textContent).toBe("1Y");
  });

  it("GIP shows its explicit demoOhlcv('1m') history with the Demo data label", async () => {
    const hub = fakeHub((q) => {
      if (q.interval !== undefined && q.interval !== "1d") throw rejection;
      return encodeOhlcvArrow(weekdayBars(10, Date.UTC(2024, 0, 1) / 1000));
    });
    mount(hub, { code: "GIP" });
    await settle();
    expect(hub.queries.map((q) => q.interval)).toEqual(["1m"]);
    const expected = lastSessions(demoOhlcvBars(FIGI, "1m", { symbol: "AVGO" }), 1, NY_ZONE);
    expect(mainSeries().data).toHaveLength(expected.length);
    expect((mainSeries().data[expected.length - 1] as { time: number }).time).toBe(expected.time[expected.length - 1]);
    expect(container.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
  });

  it("GIP's explicit demo history (C2 fallback) is not demo mode for user state: the C4 store is used", async () => {
    const hub = fakeHub((q) => {
      if (q.interval !== undefined && q.interval !== "1d") throw rejection;
      return encodeOhlcvArrow(weekdayBars(10, Date.UTC(2024, 0, 1) / 1000));
    });
    const userState = createMemoryUserState([["chart.settings", "panel-1", JSON.stringify({ magnet: "weak" })]]);
    mount(hub, { code: "GIP", userState });
    await settle();
    expect(container.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    expect(stubLayers[0]?.log).toContain("magnet:weak");
  });

  it("GIP5 keeps 5 sessions; a not_ready from another component still falls back to demo bars", async () => {
    const hub = fakeHub(() => {
      throw { kind: "not_ready", detail: { component: "fetch_ohlcv_arrow" } };
    });
    mount(hub, { code: "GIP5" });
    await settle();
    const all = demoOhlcvBars(FIGI, "1m", {});
    expect(mainSeries().data.length).toBe(lastSessions(all, 5, NY_ZONE).length);
    expect(container.querySelector(".ui-demo-badge")).not.toBeNull();
  });
});

describe("GIP host intraday (SPEC-0011 C2 Amendment)", () => {
  function withStatus(buf: ArrayBuffer, status: Record<string, unknown>): ArrayBuffer {
    const t = tableFromIPC(new Uint8Array(buf));
    const schema = new Schema(t.schema.fields, new Map([["sentinel.status", JSON.stringify(status)]]));
    const bytes = tableToIPC(new Table(schema), "stream");
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
  }

  it("asks the host for the listing's 1m bars, offers 1m/5m/15m and re-asks at 5m; no demo label", async () => {
    const minute = 60;
    const start = Math.floor(Date.now() / 1000 / 86_400) * 86_400 + 14 * 3600;
    const bars = weekdayBars(30, start);
    for (let i = 0; i < bars.length; i++) bars.time[i] = start + i * minute;
    const hub = fakeHub(() => encodeOhlcvArrow(bars));
    mount(hub, { code: "GIP", symbol: "AVGO US" });
    await settle();
    const first = hub.queries[0] as { interval?: string; listing?: { ticker: string; exchange: string }; mode?: string };
    expect(first.interval).toBe("1m");
    expect(first.listing).toEqual({ ticker: "AVGO", exchange: "US" });
    expect(first.mode).toBe("Raw");
    expect(container.querySelector(".ui-demo-badge")).toBeNull();
    container.querySelector<HTMLElement>(".chart-topbar__interval")?.click();
    const opts = [...uiLayer().querySelectorAll<HTMLElement>(".ui-listbox__item")].map((e) => e.dataset["value"]);
    expect(opts).toEqual(["1m", "5m", "15m"]);
    (uiLayer().querySelector('.ui-listbox__item[data-value="5m"]') as HTMLElement).click();
    await settle();
    expect(hub.queries.map((q) => (q as { interval?: string }).interval)).toEqual(["1m", "5m"]);
  });

  it("a withheld first answer (NOT_KNOWN_AS_OF) is asked again with a fresh cutoff", async () => {
    let n = 0;
    const start = Math.floor(Date.now() / 1000 / 86_400) * 86_400 + 14 * 3600;
    const bars = weekdayBars(5, start);
    for (let i = 0; i < bars.length; i++) bars.time[i] = start + i * 60;
    const hub = fakeHub(() =>
      n++ === 0 ? withStatus(encodeOhlcvArrow(weekdayBars(0, 0)), { state: "unavailable", reason: "NOT_KNOWN_AS_OF" }) : encodeOhlcvArrow(bars),
    );
    mount(hub, { code: "GIP", symbol: "AVGO US" });
    await settle();
    await new Promise((r) => setTimeout(r, INTRADAY_RETRY_MS + 100));
    await settle();
    expect(hub.queries.length).toBe(2);
    expect(mainSeries().data.length).toBeGreaterThan(0);
  });

  it("an empty answer with NO_SOURCE says intraday bars need personal-use sources", async () => {
    const hub = fakeHub(() => withStatus(encodeOhlcvArrow(weekdayBars(0, 0)), { state: "unavailable", reason: "NO_SOURCE" }));
    mount(hub, { code: "GIP", symbol: "PETR4 B3" });
    await settle();
    expect(statementTexts().join(" ")).toContain(INTRADAY_OFF_LEAD);
    expect(container.querySelector(".ui-demo-badge")).toBeNull();
  });
});

describe("Missing values (§4.4.1)", () => {
  function holed(): Bars {
    const b = weekdayBars(60, Date.UTC(2024, 0, 1) / 1000);
    for (const i of [3, 41]) {
      b.open[i] = Number.NaN;
      b.high[i] = Number.NaN;
      b.low[i] = Number.NaN;
      b.close[i] = Number.NaN;
      b.volume[i] = Number.NaN;
    }
    b.volume[5] = Number.NaN;
    return b;
  }

  it("setData holds whitespace at the null rows; CSV export has empty fields; legend shows —", async () => {
    const bars = holed();
    const host = fakeHost();
    registerPanelHost(container, host);
    mount(realHub(bars));
    await settle();
    const data = mainSeries().data as Record<string, unknown>[];
    for (const i of [3, 41]) expect(data[i]).toEqual({ time: bars.time[i] });
    expect(data[5]).toHaveProperty("close");
    const vol = chartOf().series.find((s) => s.type === "Histogram" && !s.removed);
    const vdata = vol?.data as Record<string, unknown>[];
    for (const i of [3, 5, 41]) expect(vdata[i]).toEqual({ time: bars.time[i] });
    expect(vdata[6]).toHaveProperty("value", bars.volume[6]);
    const csv = (await host.exportHandler?.("csv"))?.data as string;
    const lines = csv.trimEnd().split("\n");
    expect(lines[0]).toBe(CSV_HEADER);
    // D bars export the session date (D3), never a midnight instant.
    expect(lines[4]).toMatch(/^\d{4}-\d\d-\d\d,,,,,$/);
    expect(lines[6]).toMatch(/,$/);
    chartOf().emitCrosshair({ time: bars.time[3], point: { x: 1, y: 1 } });
    const vals = [...container.querySelectorAll(".chart-legend__main .chart-legend__v")].map((e) => e.textContent);
    expect(vals).toEqual(["—", "—", "—", "—", "—"]);
  });

  it("CSV export covers the visible bars only", async () => {
    const bars = weekdayBars(20, Date.UTC(2024, 0, 1) / 1000);
    const host = fakeHost();
    registerPanelHost(container, host);
    mount(realHub(bars));
    await settle();
    chartOf().ts.logicalRange = { from: 2.3, to: 5.7 };
    const csv = (await host.exportHandler?.("csv"))?.data as string;
    expect(csv.trimEnd().split("\n")).toHaveLength(1 + 3);
  });

  it("a close-only fixture opens as Line with the candle types disabled", async () => {
    const bars = weekdayBars(50, Date.UTC(2024, 0, 1) / 1000);
    mount(fakeHub(() => encodeOhlcvArrow(bars, { columns: ["close", "volume"] })));
    await settle();
    expect(mainSeries().type).toBe("Line");
    topButton("Line").click();
    const items = [...uiLayer().querySelectorAll<HTMLElement>(".ui-menu__item")];
    for (const id of ["candles", "bars", "hollow", "heikin-ashi"]) {
      const it2 = items.find((e) => e.dataset["id"] === id);
      expect(it2?.classList.contains("is-disabled")).toBe(true);
      expect(it2?.dataset["tip"]).toBe("This series has closes only");
    }
    expect(items.find((e) => e.dataset["id"] === "area")?.classList.contains("is-disabled")).toBe(false);
  });
});

describe("GIP forming bar and quote silence (§4.4, §4.4.4)", () => {
  it("quotes fold into the forming 1-minute bar once per rAF; a new minute appends; indicators recompute", async () => {
    const hub = demoHub();
    const { ctx } = mount(hub, { code: "GIP" });
    await settle();
    expect(hub.topics).toEqual([`market:quote:${FIGI}`]);
    const s = mainSeries();
    const n0 = s.data.length;
    const lastT = (s.data[n0 - 1] as { time: number }).time;
    const meta = { code: "A" as const, sourceProvider: "test-feed", updatedAtUtc: "2026-12-07T15:45:30Z" };
    const t0 = lastT * 1000;
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([quoteRow(t0 + 20_000, 500, 1000)]), meta);
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([quoteRow(t0 + 30_000, 501, 1500)]), meta);
    const updatesBefore = s.updates.length;
    expect(raf.pending()).toBe(1);
    raf.flush();
    expect(s.updates.length).toBe(updatesBefore + 1);
    const formed = s.data[n0 - 1] as { high: number; close: number };
    expect(formed.close).toBe(501);
    expect(formed.high).toBe(501);
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([quoteRow(t0 + 70_000, 502, 1600)]), meta);
    raf.flush();
    expect(s.data.length).toBe(n0 + 1);
    expect((s.data[n0] as { time: number; close: number }).time).toBe(lastT + 60);
    const vol = chartOf().series.find((x) => x.type === "Histogram" && !x.removed);
    expect((vol?.data[vol.data.length - 1] as { value: number }).value).toBe(100);
    expect(ctx.freshness[ctx.freshness.length - 1]?.code).toBe("*");
  });

  it("quote silence → freshness S and a dimmed last-price tag", async () => {
    const hub = demoHub();
    const { ctx } = mount(hub, { code: "GIP" });
    await settle();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const s = mainSeries();
    const lastT = (s.data[s.data.length - 1] as { time: number }).time;
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([quoteRow(lastT * 1000 + 5_000, 600)]), { code: "A", sourceProvider: "test-feed", updatedAtUtc: "x" });
    raf.flush();
    const before = s.priceLines[0]?.opts["axisLabelColor"];
    expect(before).toMatch(/^#/);
    vi.advanceTimersByTime(QUOTE_SILENCE_MS + 1);
    expect(ctx.freshness[ctx.freshness.length - 1]?.code).toBe("S");
    const after = s.priceLines[0]?.opts["axisLabelColor"] as string;
    expect(after).toMatch(CHART_COLOR_RE);
    expect(after.startsWith("rgba(")).toBe(true);
  });
});

describe("G live quotes (§4.4 States, D5)", () => {
  it("G subscribes to its quote topic for freshness and the silence dimming, without rebuilding daily bars", async () => {
    const hub = demoHub();
    const { ctx } = mount(hub);
    await settle();
    expect(hub.topics).toEqual([`market:quote:${FIGI}`]);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const s = mainSeries();
    const n0 = s.data.length;
    const lastT = (s.data[n0 - 1] as { time: number }).time;
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([quoteRow(lastT * 1000 + 5_000, 600)]), { code: "A", sourceProvider: "test-feed", updatedAtUtc: "2026-12-07T15:45:30Z" });
    raf.flush();
    expect(s.data.length).toBe(n0);
    expect(s.updates).toHaveLength(0);
    const before = s.priceLines[0]?.opts["axisLabelColor"] as string;
    expect(before).toMatch(/^#/);
    vi.advanceTimersByTime(QUOTE_SILENCE_MS + 1);
    expect(ctx.freshness[ctx.freshness.length - 1]?.code).toBe("S");
    expect((s.priceLines[0]?.opts["axisLabelColor"] as string).startsWith("rgba(")).toBe(true);
  });
});

describe("setVisible (§4.2)", () => {
  it.each(["GIP", "GIP5"])("%s: setVisible(false) stops rAF, demo ticks, the silence timer and redraws; setVisible(true) resumes", async (code) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    raf = stubRaf();
    const hub = fakeHub(() => new ArrayBuffer(0));
    const { handle } = mount(hub, { code });
    for (let i = 0; i < 60; i++) await Promise.resolve();
    // The mock hub's frame flips the quote subscription to demo ticks (2 Hz).
    hub.emit(`market:quote:${FIGI}`, new ArrayBuffer(0), { code: "A", sourceProvider: "mock", updatedAtUtc: "x" });
    for (let i = 0; i < 10; i++) await Promise.resolve();
    expect(raf.pending()).toBe(1);
    raf.flush();
    vi.advanceTimersByTime(1_000);
    expect(raf.pending()).toBe(1);
    raf.flush();
    // Running now: the 2 Hz demo tick interval (the frozen-demo-only silence exemption does not apply).
    expect(vi.getTimerCount()).toBeGreaterThanOrEqual(1);
    const clearInterval = vi.spyOn(globalThis, "clearInterval");
    handle.setVisible(false);
    // The demo tick interval is cleared and no timer is left running while hidden (§7 setVisible).
    expect(clearInterval).toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
    clearInterval.mockRestore();
    const requested = raf.requested();
    const updates = lwc.calls.filter((c) => c.method === "update").length;
    vi.advanceTimersByTime(10_000);
    expect(raf.requested()).toBe(requested);
    expect(raf.pending()).toBe(0);
    expect(lwc.calls.filter((c) => c.method === "update").length).toBe(updates);
    expect(stubLayers[0]?.log).toContain("visible:false");
    handle.setVisible(true);
    expect(vi.getTimerCount()).toBeGreaterThanOrEqual(1);
    vi.advanceTimersByTime(600);
    expect(raf.pending()).toBe(1);
    raf.flush();
    expect(lwc.calls.filter((c) => c.method === "update").length).toBeGreaterThan(updates);
  });
});

describe("Keyboard (§4.1 routing, §4.4)", () => {
  it("consumes ←/→/+/−/Home/End/Alt+S and what the layer consumes; everything else reaches the shell", async () => {
    mount(demoHub());
    await settle();
    const root = container.querySelector<HTMLElement>(".chart-widget");
    if (root === null) throw new Error("no root");
    const shell = vi.fn();
    document.addEventListener("keydown", shell);
    const fire = (init: KeyboardEventInit): KeyboardEvent => {
      const ev = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
      root.dispatchEvent(ev);
      return ev;
    };
    chartOf().ts.logicalRange = { from: 10, to: 50 };
    for (const key of ["ArrowLeft", "ArrowRight", "+", "-", "Home", "End"]) expect(fire({ key }).defaultPrevented).toBe(true);
    const ranges = lwc.calls.filter((c) => c.method === "setVisibleLogicalRange").map((c) => c.args[0]);
    expect(ranges[0]).toEqual({ from: 9, to: 49 });
    expect(shell).not.toHaveBeenCalled();
    for (const init of [
      { key: "k", ctrlKey: true },
      { key: "`" },
      { key: "§" },
      { key: "F1" },
      { key: "Tab" },
      { key: "ArrowLeft", shiftKey: true },
      { key: "ArrowRight", altKey: true },
      { key: "ArrowUp", ctrlKey: true, altKey: true },
      { key: "t", ctrlKey: true },
      { key: "w", ctrlKey: true },
      { key: "s", ctrlKey: true },
      { key: "z", ctrlKey: true },
      { key: "Escape" },
    ]) {
      expect(fire(init).defaultPrevented).toBe(false);
    }
    expect(shell).toHaveBeenCalledTimes(13);
    const layer = stubLayers[0];
    layer?.consume.add("Escape");
    expect(fire({ key: "Escape" }).defaultPrevented).toBe(true);
    expect(shell).toHaveBeenCalledTimes(13);
    document.removeEventListener("keydown", shell);
  });
});

describe("Chart colours and theme (§4.4.5)", () => {
  it("--up change + <html> class mutation → applyOptions with the new colour within one rAF; themechange also repaints", async () => {
    mount(demoHub());
    await settle();
    raf.flush();
    const s = mainSeries();
    const before = lwc.calls.length;
    document.documentElement.style.setProperty("--up", "#00ff00");
    document.documentElement.classList.add("theme-x");
    await settle(3);
    expect(raf.flush()).toBeGreaterThanOrEqual(1);
    const after = lwc.calls.slice(before);
    const seriesApply = after.find((c) => c.target === s.id && c.method === "applyOptions");
    expect((seriesApply?.args[0] as { upColor?: string }).upColor).toBe("#00ff00");
    expect(after.some((c) => c.target === chartOf().id && c.method === "applyOptions")).toBe(true);
    expect(stubLayers[0]?.log).toContain("repaint");
    const n = lwc.calls.length;
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    raf.flush();
    expect(lwc.calls.length).toBeGreaterThan(n);
  });

  it("a hidden chart repaints only on setVisible(true); zero calls after unmount", async () => {
    const { handle } = mount(demoHub());
    await settle();
    raf.flush();
    handle.setVisible(false);
    const n = lwc.calls.length;
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    raf.flush();
    expect(lwc.calls.length).toBe(n);
    handle.setVisible(true);
    raf.flush();
    expect(lwc.calls.slice(n).some((c) => c.method === "applyOptions")).toBe(true);
    handle.unmount();
    const m = lwc.calls.length;
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    document.documentElement.classList.add("theme-y");
    await settle(3);
    raf.flush();
    expect(lwc.calls.length).toBe(m);
  });

  it("a color-mix token falls back with exactly one warn per mount; an unusable --text shows the statement", async () => {
    clearLogs();
    setTokens({ "series-1": "color-mix(in srgb, white 10%, transparent)" });
    mount(demoHub());
    await settle();
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    raf.flush();
    const warns = recentLogs().filter((r) => r.level === "warn" && JSON.stringify(r.fields).includes("--series-1"));
    expect(warns).toHaveLength(1);
    document.documentElement.style.setProperty("--text", "oklch(70% 0.1 250)");
    document.documentElement.style.setProperty("--text-muted", "var(--text)");
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    raf.flush();
    expect(statementTexts().join(" ")).toContain(THEME_UNAVAILABLE_TEXT);
  });
});

describe("Lifecycle and leaks (§4.2, §5)", () => {
  it("20 mount/unmount cycles of G, GIP and GIP5 leave no chart, link member, listener, DOM node or topic behind", async () => {
    const addSpy = vi.spyOn(document, "addEventListener");
    const removeSpy = vi.spyOn(document, "removeEventListener");
    const bodyNodes = document.body.querySelectorAll("*").length;
    const hub = demoHub();
    for (let i = 0; i < 20; i++) {
      const code = (["G", "GIP", "GIP5"] as const)[i % 3] ?? "G";
      const ctx = makeCtx(hub, { figi: FIGI, symbol: "AVGO", code });
      const h = mountChart(container, ctx);
      await settle(code === "G" ? 20 : 30);
      h.unmount();
      await settle(5);
    }
    expect(lwc.liveCharts()).toHaveLength(0);
    expect(lwc.charts).toHaveLength(20);
    // i % 3 === 2 → GIP5 on cycles 2, 5, 8, 11, 14, 17.
    expect(lwc.charts.filter((c) => c.container.closest("[data-mode='GIP5']") !== null)).toHaveLength(6);
    expect(hub.topics.length).toBeGreaterThanOrEqual(20);
    expect(linkHub.memberCount()).toBe(0);
    expect(hub.subscriberCount()).toBe(0);
    expect(hub.unsubscribed).toHaveLength(hub.topics.length);
    expect(stubLayers.every((l) => l.disposed)).toBe(true);
    expect(container.childElementCount).toBe(0);
    expect(document.body.querySelectorAll("*").length).toBeLessThanOrEqual(bodyNodes);
    const added = addSpy.mock.calls.filter((c) => c[0] !== "keydown" && c[0] !== "mousedown").length;
    const removed = removeSpy.mock.calls.filter((c) => c[0] !== "keydown" && c[0] !== "mousedown").length;
    expect(added).toBe(removed);
    addSpy.mockRestore();
    removeSpy.mockRestore();
  });

  it("settings renderer: default interval, chart type, magnet default and the Link toggle", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    mount(demoHub(), { userState: createMemoryUserState() });
    await settle();
    const el = document.createElement("div");
    const dispose = host.settings?.(el);
    expect([...el.querySelectorAll(".chart-settings__label")].map((e) => e.textContent)).toEqual(["Default interval", "Default chart type", "Magnet default"]);
    expect(el.querySelector(".chart-settings__link")?.textContent).toBe(LINK_TOGGLE_LABEL);
    dispose?.();
    expect(el.childElementCount).toBe(0);
    expect(LINK_NS).toBe("chart.link");
  });
});

describe("suite-wide colour spy (§7 'Chart colours and theme')", () => {
  it("every colour passed to createChart / applyOptions / addSeries / price lines matches the two LWC forms", () => {
    expect(suiteColours.length).toBeGreaterThan(100);
    const bad = suiteColours.filter((c) => !CHART_COLOR_RE.test(c));
    expect(bad).toEqual([]);
  });

  it("helper sanity: a W bar starts on Monday", () => {
    const w = resampleBars(weekdayBars(10, Date.UTC(2024, 0, 3) / 1000), "W");
    expect(new Date((w.time[0] ?? 0) * 1000).getUTCDay()).toBe(1);
    expect(DAY).toBe(86_400);
  });
});
