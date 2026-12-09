// @vitest-environment jsdom
// PR #92 review fix: changing the chart type rebinds the real drawing layer to the new series instead of
// recreating it, so undo/redo, the magnet, hide-all and the drawings survive (SPEC-0008 §4.4, §4.4.2:
// the stacks are cleared only on a security or scope change).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { linkHub } from "../chart/link/hub";
import { mountChart } from "../chart/widget";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { resetDemoUserState } from "../data/user-state";
import { clearRoot, fakeHub, makeCtx, setTokens, settle, stubRaf } from "./helpers/chart-harness";
import { lwc } from "./helpers/fake-lwc";

const FIGI = demoSecurityBySymbol("AVGO")?.figi ?? "";

function rect(w: number, h: number): DOMRect {
  return { left: 0, top: 0, right: w, bottom: h, width: w, height: h, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
}

function ptr(el: HTMLElement, type: string, x: number, y: number): void {
  el.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, pointerId: 1, bubbles: true, cancelable: true }));
}

function key(target: HTMLElement, k: string, init: KeyboardEventInit = {}): KeyboardEvent {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(ev);
  return ev;
}

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
});

afterEach(() => {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  vi.unstubAllGlobals();
  clearRoot();
});

describe("chart type change keeps the drawing layer state", () => {
  it("draw, magnet on, hide all, switch to Line: Ctrl+Z still undoes the drawing; magnet and hide-all kept", async () => {
    stubRaf();
    const el = document.createElement("div");
    document.body.append(el);
    const h = mountChart(el, makeCtx(fakeHub(() => new ArrayBuffer(0)), { figi: FIGI, symbol: "AVGO" }));
    await settle(60);
    const root = el.querySelector<HTMLElement>(".chart-widget");
    const plot = el.querySelector<HTMLElement>(".chart-plot");
    const undoBtn = el.querySelector<HTMLButtonElement>('.chart-topbar button[aria-label="Undo drawing"]');
    if (root === null || plot === null || undoBtn === null) throw new Error("chart not mounted");
    plot.getBoundingClientRect = () => rect(800, 500);
    expect(undoBtn.disabled).toBe(true);
    // A trend line (fake geometry: x = 10·logical, y = 500 − price).
    key(root, "t", { altKey: true, code: "KeyT" });
    for (const [x, y] of [
      [100, 300],
      [300, 200],
    ] as const) {
      ptr(plot, "pointerdown", x, y);
      ptr(plot, "pointerup", x, y);
    }
    expect(undoBtn.disabled).toBe(false);
    key(root, "g", { altKey: true, code: "KeyG" });
    key(root, "d", { altKey: true, code: "KeyD" });
    const tool = (id: string): HTMLElement => {
      const b = el.querySelector<HTMLElement>(`.chart-tools [data-tool="${id}"]`);
      if (b === null) throw new Error(`no tool ${id}`);
      return b;
    };
    expect(tool("magnet").classList.contains("is-on")).toBe(true);
    expect(tool("hide").classList.contains("is-on")).toBe(true);
    const toolbar = el.querySelector(".chart-tools .dl-toolbar");
    // Switch the chart type to Line.
    el.querySelector<HTMLButtonElement>(".chart-topbar__type")?.click();
    (document.querySelector('#ui-layer .ui-menu__item[data-id="line"]') as HTMLElement).click();
    await settle(20);
    expect(el.querySelector(".chart-tools .dl-toolbar")).toBe(toolbar);
    expect(tool("magnet").classList.contains("is-on")).toBe(true);
    expect(tool("hide").classList.contains("is-on")).toBe(true);
    expect(undoBtn.disabled).toBe(false);
    // The primitive moved to the new series: one detach, two attaches in total.
    expect(lwc.calls.filter((c) => c.method === "detachPrimitive")).toHaveLength(1);
    expect(lwc.calls.filter((c) => c.method === "attachPrimitive")).toHaveLength(2);
    const ev = key(root, "z", { ctrlKey: true });
    expect(ev.defaultPrevented).toBe(true);
    expect(undoBtn.disabled).toBe(true);
    h.unmount();
    el.remove();
  });
});
