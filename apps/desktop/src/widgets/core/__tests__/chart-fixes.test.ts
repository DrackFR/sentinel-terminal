// @vitest-environment jsdom
// PR #92 review fixes on the chart widget (SPEC-0008 §4.2 setVisible, §4.4 States, §4.4.3 "On mount" and
// "Range", top-bar menus): first-layout range vs the group range, hidden members of a link group, the
// empty-history statement under live quotes, top-bar menus on unmount, and "Reset zoom" publishing.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../chart/drawings/layer", async () => ({ createDrawingLayer: (await import("./helpers/chart-harness")).createStubLayer }));

import { encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { allocBars } from "../chart/core/types";
import { linkHub } from "../chart/link/hub";
import type { LinkHandle } from "../chart/link/hub";
import type { LinkRange } from "../chart/link/logic";
import { NO_BARS_LEAD, mountChart } from "../chart/widget";
import type { ChartHandle } from "../chart/widget";
import { encodeQuotes } from "../data/arrow";
import { resetDemoUserState } from "../data/user-state";
import { DAY, clearRoot, fakeHub, makeCtx, setTokens, settle, stubLayers, stubRaf, weekdayBars } from "./helpers/chart-harness";
import type { FakeHub, RafQueue, StubLayer } from "./helpers/chart-harness";
import { lwc } from "./helpers/fake-lwc";
import type { FakeChart } from "./helpers/fake-lwc";

const FIGI = "BCG000000019";
const JAN01 = Date.UTC(2024, 0, 1) / 1000;
const handles: ChartHandle[] = [];
const containers: HTMLElement[] = [];
let raf: RafQueue;

function mountIn(hub: FakeHub, o: { group?: string; code?: string } = {}): { chart: FakeChart; handle: ChartHandle; el: HTMLElement } {
  const el = document.createElement("div");
  document.body.append(el);
  containers.push(el);
  const handle = mountChart(el, makeCtx(hub, { figi: FIGI, symbol: "TEST", group: o.group ?? "A", code: o.code ?? "G", panelId: `p-${containers.length}` }));
  handles.push(handle);
  const chart = lwc.charts[lwc.charts.length - 1];
  if (chart === undefined) throw new Error("no chart");
  return { chart, handle, el };
}

function mountG(group = "A"): { chart: FakeChart; handle: ChartHandle; el: HTMLElement } {
  const bars = weekdayBars(60, JAN01);
  return mountIn(fakeHub(() => encodeOhlcvArrow(bars)), { group });
}

function callsOf(chart: FakeChart, method: string): unknown[][] {
  return lwc.calls.filter((c) => c.target === chart.id && c.method === method).map((c) => [...c.args]);
}

function rangeCalls(chart: FakeChart): unknown[] {
  return lwc.calls.filter((c) => c.target === `${chart.id}.timeScale` && c.method === "setVisibleRange").map((c) => c.args[0]);
}

function probe(group: string): { handle: LinkHandle; ranges: LinkRange[] } {
  const ranges: LinkRange[] = [];
  const handle = linkHub.join({ getGroup: () => group, isEnabled: () => true, onCrosshair: () => undefined, onRange: (r) => ranges.push(r) });
  return { handle, ranges };
}

function layerOf(chart: FakeChart): StubLayer {
  const l = stubLayers.find((x) => (x.host.chart as unknown) === chart);
  if (l === undefined) throw new Error("no layer");
  return l;
}

function uiLayer(): HTMLElement {
  return document.getElementById("ui-layer") ?? document.body;
}

function statementTexts(root: HTMLElement): string[] {
  return [...root.querySelectorAll(".chart-statements .ui-statement")].map((e) => e.textContent ?? "");
}

/** Daily link range (midday seconds) of two weekday dates. */
function dayRange(a: [number, number, number], b: [number, number, number]): LinkRange {
  return { from: Date.UTC(...a) / 1000 + DAY / 2, to: Date.UTC(...b) / 1000 + DAY / 2 };
}

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
  stubLayers.length = 0;
  raf = stubRaf();
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  for (const c of containers.splice(0)) c.remove();
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  vi.unstubAllGlobals();
  clearRoot();
});

describe("first layout vs the group range (§4.4.3 On mount)", () => {
  it("the local default applied on the first non-zero width does not override the group range applied on mount", async () => {
    const p = probe("A");
    const r = dayRange([2024, 1, 5], [2024, 1, 16]);
    p.handle.publishRange(r);
    const one = mountG("A");
    await settle();
    const want = { from: Date.UTC(2024, 1, 5) / 1000, to: Date.UTC(2024, 1, 16) / 1000 };
    expect(one.chart.ts.getVisibleRange()).toEqual(want);
    // autoSize lays the chart out: the widget re-applies its local range selection, then the group range again.
    one.chart.ts.emitSize(800, 400);
    const calls = rangeCalls(one.chart);
    expect(calls[calls.length - 1]).toEqual(want);
    expect(one.chart.ts.getVisibleRange()).toEqual(want);
    // Nothing was published back to the group.
    expect(p.ranges).toEqual([]);
    p.handle.leave();
  });

  it("without a group range the first layout keeps the local default", async () => {
    const one = mountG("A");
    await settle();
    const before = one.chart.ts.getVisibleRange();
    one.chart.ts.emitSize(800, 400);
    expect(one.chart.ts.getVisibleRange()).toEqual(before);
  });
});

describe("a hidden chart takes no part in link sync (§4.2 setVisible(false))", () => {
  it("ignores crosshair messages, stores ranges until shown, publishes nothing while hidden", async () => {
    const one = mountG("A");
    const two = mountG("A");
    await settle();
    two.handle.setVisible(false);
    const crossBefore = callsOf(two.chart, "setCrosshairPosition").length;
    const rangeBefore = rangeCalls(two.chart).length;
    one.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 10, y: 10 } });
    one.chart.emitCrosshair({});
    expect(callsOf(two.chart, "setCrosshairPosition")).toHaveLength(crossBefore);
    expect(callsOf(two.chart, "clearCrosshairPosition")).toHaveLength(0);
    const from = Date.UTC(2024, 1, 5) / 1000;
    const to = Date.UTC(2024, 1, 16) / 1000;
    one.chart.ts.emitUserRange({ from, to });
    expect(rangeCalls(two.chart)).toHaveLength(rangeBefore);
    // A hidden member publishes neither crosshair nor range.
    const p = probe("A");
    two.chart.emitCrosshair({ time: Date.UTC(2024, 1, 8) / 1000, point: { x: 10, y: 10 } });
    expect(callsOf(one.chart, "setCrosshairPosition")).toHaveLength(0);
    two.chart.ts.emitUserRange({ from: Date.UTC(2024, 0, 10) / 1000, to: Date.UTC(2024, 0, 20) / 1000 });
    expect(p.ranges).toEqual([]);
    expect(one.chart.ts.getVisibleRange()).toEqual({ from, to });
    // On show, the range received while hidden is applied.
    two.handle.setVisible(true);
    const after = rangeCalls(two.chart);
    expect(after.length).toBe(rangeBefore + 1);
    expect(after[after.length - 1]).toEqual({ from, to });
    // Visible again: it receives the crosshair.
    one.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 10, y: 10 } });
    expect(callsOf(two.chart, "setCrosshairPosition").length).toBe(crossBefore + 1);
    p.handle.leave();
  });

  it("several ranges received while hidden: only the latest group range is applied, on show", async () => {
    const one = mountG("A");
    const two = mountG("A");
    await settle();
    two.handle.setVisible(false);
    const rangeBefore = rangeCalls(two.chart).length;
    const p = probe("A");
    p.handle.publishRange(dayRange([2024, 1, 1], [2024, 1, 9]));
    p.handle.publishRange(dayRange([2024, 1, 5], [2024, 1, 16]));
    expect(rangeCalls(two.chart)).toHaveLength(rangeBefore);
    two.handle.setVisible(true);
    // Only the latest group range is applied, once.
    expect(rangeCalls(two.chart).slice(rangeBefore)).toEqual([{ from: Date.UTC(2024, 1, 5) / 1000, to: Date.UTC(2024, 1, 16) / 1000 }]);
    expect(one.chart.ts.getVisibleRange()).toEqual({ from: Date.UTC(2024, 1, 5) / 1000, to: Date.UTC(2024, 1, 16) / 1000 });
    p.handle.leave();
  });
});

describe("GIP empty history filled by live quotes (§4.4 States)", () => {
  it("the 'No bars in this range.' statement is removed once quotes build bars", async () => {
    const hub = fakeHub(() => encodeOhlcvArrow(allocBars(0)));
    const { el } = mountIn(hub, { code: "GIP", group: "None" });
    await settle();
    expect(statementTexts(el).some((t) => t.startsWith(NO_BARS_LEAD))).toBe(true);
    const tsMs = Date.UTC(2026, 11, 7, 15, 30);
    const row = { figi: FIGI, tsNs: tsMs * 1e6, bid: 99.99, ask: 100.01, last: 100, bidSize: 1, askSize: 1, volume: 1000 };
    hub.emit(`market:quote:${FIGI}`, encodeQuotes([row]), { code: "A", sourceProvider: "test-feed", updatedAtUtc: "2026-12-07T15:30:00Z" });
    raf.flush();
    const main = lwc.liveCharts()[0]?.series.find((s) => !s.removed && s.paneIndex === 0 && s.priceLines.length > 0);
    expect(main?.data.length).toBe(1);
    expect(statementTexts(el).some((t) => t.startsWith(NO_BARS_LEAD))).toBe(false);
  });
});

describe("top-bar menus on unmount", () => {
  it("opening one menu closes the other; unmount closes the chart-type menu and its items do nothing", async () => {
    const one = mountG("None");
    await settle();
    const typeBtn = one.el.querySelector<HTMLButtonElement>(".chart-topbar__type");
    const saveBtn = one.el.querySelector<HTMLButtonElement>(".chart-topbar__save");
    if (typeBtn === null || saveBtn === null) throw new Error("no top-bar buttons");
    typeBtn.click();
    expect(uiLayer().querySelectorAll(".ui-menu")).toHaveLength(1);
    saveBtn.click();
    expect(uiLayer().querySelectorAll(".ui-menu")).toHaveLength(1);
    expect(uiLayer().querySelector('.ui-menu__item[data-id="save-as"]')).not.toBeNull();
    typeBtn.click();
    const line = uiLayer().querySelector<HTMLElement>('.ui-menu__item[data-id="line"]');
    if (line === null) throw new Error("no type menu");
    const h = handles.pop();
    h?.unmount();
    expect(uiLayer().querySelectorAll(".ui-menu")).toHaveLength(0);
    const before = lwc.calls.length;
    expect(() => line.click()).not.toThrow();
    expect(lwc.calls.length).toBe(before);
  });

  it("unmount closes the Save ▾ menu; a late 'Save template as…' opens nothing", async () => {
    const one = mountG("None");
    await settle();
    one.el.querySelector<HTMLButtonElement>(".chart-topbar__save")?.click();
    const saveAs = uiLayer().querySelector<HTMLElement>('.ui-menu__item[data-id="save-as"]');
    if (saveAs === null) throw new Error("no save menu");
    handles.pop()?.unmount();
    expect(uiLayer().querySelectorAll(".ui-menu")).toHaveLength(0);
    expect(() => saveAs.click()).not.toThrow();
    expect(uiLayer().querySelector(".chart-tpl-save")).toBeNull();
    expect(uiLayer().querySelectorAll(".ui-popover")).toHaveLength(0);
  });
});

describe("Reset zoom is a user action (§4.4.3 Range)", () => {
  it("drawing tool 8 'Reset zoom' publishes the reset range once to the link group", async () => {
    const one = mountG("A");
    const two = mountG("A");
    await settle();
    const p = probe("A");
    one.chart.ts.emitUserRange({ from: Date.UTC(2024, 1, 5) / 1000, to: Date.UTC(2024, 1, 16) / 1000 });
    expect(p.ranges).toHaveLength(1);
    p.ranges.length = 0;
    const twoBefore = rangeCalls(two.chart).length;
    layerOf(one.chart).host.zoomReset();
    const applied = one.chart.ts.getVisibleRange();
    if (applied === null) throw new Error("no range");
    // 1Y on 60 daily bars: first to last bar.
    expect(applied.from).toBe(JAN01);
    expect(p.ranges).toEqual([{ from: applied.from + DAY / 2, to: applied.to + DAY / 2 }]);
    expect(rangeCalls(two.chart).slice(twoBefore)).toEqual([applied]);
    // The chart's own delayed range event is not published a second time.
    for (const h of [...one.chart.ts.rangeHandlers]) h({ ...applied });
    expect(p.ranges).toHaveLength(1);
    p.handle.leave();
  });
});
