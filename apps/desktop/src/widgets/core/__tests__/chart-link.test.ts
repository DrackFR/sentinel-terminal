// @vitest-environment jsdom
// Linked charts wiring (SPEC-0008 §4.4.3 "Wiring", "On mount", "Per-panel toggle"; §7 "Linked charts":
// 3 G mounts in groups A, A, B on stubbed charts, and the Link toggle C4 key).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../chart/drawings/layer", async () => ({ createDrawingLayer: (await import("./helpers/chart-harness")).createStubLayer }));

import type { UserStateStore } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import { encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { linkHub } from "../chart/link/hub";
import type { LinkHandle } from "../chart/link/hub";
import type { LinkRange } from "../chart/link/logic";
import { LINK_NS, LINK_OFF_JSON, LINK_TOGGLE_LABEL, mountChart } from "../chart/widget";
import type { ChartHandle } from "../chart/widget";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import { DAY, clearRoot, fakeHost, fakeHub, makeCtx, setTokens, settle, stubLayers, stubRaf, weekdayBars } from "./helpers/chart-harness";
import type { FakeHost } from "./helpers/chart-harness";
import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";
import type { FakeChart } from "./helpers/fake-lwc";

const FIGI = "BCG000000019";
const MAR01 = Date.UTC(2024, 2, 1) / 1000;
const handles: ChartHandle[] = [];
const containers: HTMLElement[] = [];

function mountG(
  group: string,
  opts: { panelId?: string; userState?: UserStateStore; host?: boolean } = {},
): { chart: FakeChart; handle: ChartHandle; el: HTMLElement; host: FakeHost | undefined } {
  const bars = weekdayBars(60, Date.UTC(2024, 0, 1) / 1000);
  const hub = fakeHub(() => encodeOhlcvArrow(bars));
  const el = document.createElement("div");
  document.body.append(el);
  containers.push(el);
  const host = opts.host === true ? fakeHost(opts.panelId) : undefined;
  if (host !== undefined) registerPanelHost(el, host);
  const ctx = makeCtx(hub, {
    figi: FIGI,
    symbol: "TEST",
    group,
    panelId: opts.panelId ?? `p-${containers.length}`,
    ...(opts.userState !== undefined ? { userState: opts.userState } : {}),
  });
  const handle = mountChart(el, ctx);
  handles.push(handle);
  const chart = lwc.charts[lwc.charts.length - 1];
  if (chart === undefined) throw new Error("no chart");
  return { chart, handle, el, host };
}

function callsOf(chart: FakeChart, method: string): unknown[][] {
  return lwc.calls.filter((c) => c.target === chart.id && c.method === method).map((c) => [...c.args]);
}

function rangeCalls(chart: FakeChart): unknown[] {
  return lwc.calls.filter((c) => c.target === `${chart.id}.timeScale` && c.method === "setVisibleRange").map((c) => c.args[0]);
}

/** A bare hub member standing for another chart of group A (records what it receives). */
function probe(group: string): { handle: LinkHandle; crosshair: (number | null)[]; ranges: LinkRange[] } {
  const crosshair: (number | null)[] = [];
  const ranges: LinkRange[] = [];
  const handle = linkHub.join({
    getGroup: () => group,
    isEnabled: () => true,
    onCrosshair: (s) => crosshair.push(s),
    onRange: (r) => ranges.push(r),
  });
  return { handle, crosshair, ranges };
}

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
  stubLayers.length = 0;
  stubRaf();
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  for (const c of containers.splice(0)) c.remove();
  expect(lwc.colorsPassed().filter((c) => !CHART_COLOR_RE.test(c))).toEqual([]);
  vi.unstubAllGlobals();
  clearRoot();
});

describe("3 G mounts in groups A, A, B (§4.4.3 Wiring)", () => {
  it("a crosshair move on #1 sets the crosshair on #2 only; leaving clears it", async () => {
    const one = mountG("A");
    const two = mountG("A");
    const three = mountG("B");
    await settle();
    const t = Date.UTC(2024, 1, 7) / 1000;
    one.chart.emitCrosshair({ time: t, point: { x: 10, y: 10 } });
    const set2 = callsOf(two.chart, "setCrosshairPosition");
    expect(set2).toHaveLength(1);
    expect(set2[0]?.[1]).toBe(t);
    expect(callsOf(three.chart, "setCrosshairPosition")).toHaveLength(0);
    expect(callsOf(one.chart, "setCrosshairPosition")).toHaveLength(0);
    one.chart.emitCrosshair({});
    expect(callsOf(two.chart, "clearCrosshairPosition")).toHaveLength(1);
    expect(callsOf(three.chart, "clearCrosshairPosition")).toHaveLength(0);
  });

  it("a daily chart receiving an intraday time of 2024-03-05 13:00Z selects the 2024-03-05 bar", async () => {
    const bars = weekdayBars(10, MAR01);
    const hub = fakeHub(() => encodeOhlcvArrow(bars));
    const el = document.createElement("div");
    document.body.append(el);
    containers.push(el);
    handles.push(mountChart(el, makeCtx(hub, { figi: FIGI, symbol: "TEST", group: "A" })));
    await settle();
    const chart = lwc.charts[0] as FakeChart;
    const p = probe("A");
    p.handle.publishCrosshair(Date.UTC(2024, 2, 5, 13) / 1000);
    const set = callsOf(chart, "setCrosshairPosition");
    expect(set).toHaveLength(1);
    expect(set[0]?.[1]).toBe(Date.UTC(2024, 2, 5) / 1000);
    const i = bars.time.indexOf(Date.UTC(2024, 2, 5) / 1000);
    expect(set[0]?.[0]).toBe(bars.close[i]);
    p.handle.publishCrosshair(null);
    expect(callsOf(chart, "clearCrosshairPosition")).toHaveLength(1);
    p.handle.leave();
  });

  it("a user range on #1 reaches #2 (clamped, bar-snapped) but not #3; a range applied from the hub is not re-published", async () => {
    const one = mountG("A");
    const two = mountG("A");
    const three = mountG("B");
    await settle();
    const p = probe("A");
    const before2 = rangeCalls(two.chart).length;
    const before3 = rangeCalls(three.chart).length;
    const from = Date.UTC(2024, 1, 5) / 1000;
    const to = Date.UTC(2024, 1, 16) / 1000;
    one.chart.ts.emitUserRange({ from, to });
    const got = rangeCalls(two.chart).slice(before2);
    expect(got).toEqual([{ from, to }]);
    expect(rangeCalls(three.chart)).toHaveLength(before3);
    // The probe got exactly the one message from #1 (shared axis: D bars at midday).
    expect(p.ranges).toEqual([{ from: from + DAY / 2, to: to + DAY / 2 }]);
    // Now the hub applies a range to #1 and #2: neither re-publishes it.
    p.ranges.length = 0;
    const r = { from: Date.UTC(2024, 1, 1) / 1000 + DAY / 2, to: Date.UTC(2024, 1, 9) / 1000 + DAY / 2 };
    p.handle.publishRange(r);
    expect(rangeCalls(one.chart).length).toBeGreaterThan(0);
    // Simulate the library firing the range event after delivery (outside the hub's guard).
    const applied = one.chart.ts.getVisibleRange();
    if (applied === null) throw new Error("no range applied");
    for (const h of [...one.chart.ts.rangeHandlers]) h({ ...applied });
    expect(p.ranges).toEqual([]);
    expect(linkHub.lastRange("A")).toEqual(r);
    p.handle.leave();
  });

  it("on mount, a chart applies the group's last range (mountAction 'apply')", async () => {
    const p = probe("A");
    const r = { from: Date.UTC(2024, 1, 5) / 1000 + DAY / 2, to: Date.UTC(2024, 1, 16) / 1000 + DAY / 2 };
    p.handle.publishRange(r);
    const one = mountG("A");
    await settle();
    const calls = rangeCalls(one.chart);
    expect(calls[calls.length - 1]).toEqual({ from: Date.UTC(2024, 1, 5) / 1000, to: Date.UTC(2024, 1, 16) / 1000 });
    p.handle.leave();
  });

  it("changing the range in this panel publishes it (mountAction 'publish')", async () => {
    const one = mountG("A");
    await settle();
    const p = probe("A");
    (one.el.querySelector('.chart-topbar__range button[data-id="1M"]') as HTMLElement).click();
    expect(p.ranges).toHaveLength(1);
    p.handle.leave();
  });
});

describe("Per-panel Link toggle (C4 chart.link / panelId)", () => {
  it("turning it off writes {\"on\":false}; turning it on deletes the key; off = neither sends nor receives", async () => {
    const userState = createMemoryUserState();
    const put = vi.spyOn(userState, "put");
    const del = vi.spyOn(userState, "delete");
    const one = mountG("A", { panelId: "panel-link", userState, host: true });
    const two = mountG("A");
    await settle();
    const el = document.createElement("div");
    const dispose = one.host?.settings?.(el);
    const box = [...el.querySelectorAll<HTMLElement>(".ui-check")].find((c) => c.textContent === LINK_TOGGLE_LABEL);
    if (box === undefined) throw new Error("no link checkbox");
    expect(box.getAttribute("aria-checked")).toBe("true");
    box.click();
    await settle(5);
    expect(put).toHaveBeenCalledWith(LINK_NS, "panel-link", LINK_OFF_JSON);
    expect(await userState.get(LINK_NS, "panel-link")).toBe('{"on":false}');
    one.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 1, y: 1 } });
    expect(callsOf(two.chart, "setCrosshairPosition")).toHaveLength(0);
    two.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 1, y: 1 } });
    expect(callsOf(one.chart, "setCrosshairPosition")).toHaveLength(0);
    box.click();
    await settle(5);
    expect(del).toHaveBeenCalledWith(LINK_NS, "panel-link");
    expect(await userState.get(LINK_NS, "panel-link")).toBeUndefined();
    two.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 1, y: 1 } });
    expect(callsOf(one.chart, "setCrosshairPosition")).toHaveLength(1);
    dispose?.();
  });

  it("a stored {\"on\":false} starts the panel unlinked", async () => {
    const userState = createMemoryUserState([[LINK_NS, "panel-off", LINK_OFF_JSON]]);
    const one = mountG("A", { panelId: "panel-off", userState });
    const two = mountG("A");
    await settle();
    two.chart.emitCrosshair({ time: Date.UTC(2024, 1, 7) / 1000, point: { x: 1, y: 1 } });
    expect(callsOf(one.chart, "setCrosshairPosition")).toHaveLength(0);
  });
});
