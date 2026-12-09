// @vitest-environment jsdom
// The chart widget with the real drawing layer (SPEC-0008 §4.4, §7 "G: ... the left toolbar exposes the
// 12 tools of §4.4 in order", demo drawings seeded in memory, colour spy, clean unmount).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { DRAWING_TOOLS } from "../chart/drawings/tools";
import { linkHub } from "../chart/link/hub";
import { THEME_CHANGE_EVENT } from "../chart/theme";
import { mountChart } from "../chart/widget";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { resetDemoUserState } from "../data/user-state";
import { clearRoot, fakeHub, makeCtx, setTokens, settle, stubRaf } from "./helpers/chart-harness";
import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";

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

describe("G with the real drawing layer", () => {
  it("left toolbar has the 12 tools in order; seeded demo drawings attach as a primitive; switching type rebinds; clean unmount", async () => {
    const raf = stubRaf();
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    const getItem = vi.spyOn(Storage.prototype, "getItem");
    const el = document.createElement("div");
    document.body.append(el);
    const h = mountChart(el, makeCtx(fakeHub(() => new ArrayBuffer(0)), { figi: FIGI, symbol: "AVGO" }));
    await settle(60);
    const tools = [...el.querySelectorAll<HTMLElement>(".chart-tools .dl-tool")].map((b) => b.dataset["tool"]);
    expect(tools).toEqual(DRAWING_TOOLS.map((t) => t.id));
    const attached = lwc.calls.filter((c) => c.method === "attachPrimitive");
    expect(attached.length).toBe(1);
    // Theme change reaches the layer (primitive redraw requested) within one frame.
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    raf.flush();
    // Switch to Line: the old series' primitive is detached and a new one attached to the new series.
    const typeBtn = [...el.querySelectorAll<HTMLButtonElement>(".chart-topbar button")].find((b) => b.textContent === "Candles");
    typeBtn?.click();
    (document.querySelector('#ui-layer .ui-menu__item[data-id="line"]') as HTMLElement).click();
    await settle(20);
    expect(lwc.calls.filter((c) => c.method === "detachPrimitive")).toHaveLength(1);
    expect(lwc.calls.filter((c) => c.method === "attachPrimitive")).toHaveLength(2);
    expect(el.querySelectorAll(".chart-tools .dl-toolbar")).toHaveLength(1);
    h.unmount();
    await settle(5);
    expect(el.childElementCount).toBe(0);
    expect(lwc.liveCharts()).toHaveLength(0);
    expect(linkHub.memberCount()).toBe(0);
    // Demo mode: drawings live in memory, never in localStorage.
    expect(setItem).not.toHaveBeenCalled();
    expect(getItem).not.toHaveBeenCalled();
    expect(lwc.colorsPassed().filter((c) => !CHART_COLOR_RE.test(c))).toEqual([]);
    el.remove();
  });
});
