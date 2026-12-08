// @vitest-environment jsdom
// SPEC-0020 §4.5 pointer gestures on the launchpad and the A1 geometry wiring (PersonalBB P-24/P-25
// (semantics)): header move, 8 resize handles, snap, dock zones, Esc, maximize, MIN_PANEL, the
// all-offscreen overlay and Cascade panels.
import { afterEach, describe, expect, it, vi } from "vitest";
import { MIN_PANEL, cascadeRects } from "../shell/geometry";
import { RESIZE_HANDLES } from "../shell/interaction";
import { OFFSCREEN_CHECK_MS } from "../shell/LaunchpadView";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  vi.useRealTimers();
});

const HOST = { width: 1920, height: 1000 };

function shell(): Harness {
  const x = makeShell("16:9", {
    measureHost: () => HOST,
    raf: (cb) => {
      cb(0);
      return 0;
    },
  });
  x.shell.layout.setZoom(1);
  return x;
}

function el(x: Harness, id: string): HTMLElement {
  return x.root.querySelector<HTMLElement>(`.panel[data-panel-id="${id}"]`) ?? x.shell.activeView.viewOf(id)!.element;
}

function mouse(target: EventTarget, type: string, x: number, y: number): void {
  target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y }));
}

function drag(x: Harness, from: Element, dx: number, dy: number, x0 = 500, y0 = 300): void {
  mouse(from, "mousedown", x0, y0);
  mouse(document, "mousemove", x0 + dx, y0 + dy);
  mouse(document, "mouseup", x0 + dx, y0 + dy);
}

function three(x: Harness): string[] {
  x.open("AAPL G");
  x.open("MSFT DES");
  x.open("TOP");
  return x.shell.layout.panels.map((p) => p.id);
}

describe("launchpad pointer gestures", () => {
  it("header drag and each of the 8 handles touch only the gesture panel until end()", () => {
    h = shell();
    const [a, b, c] = three(h);
    const layout = h.shell.layout;
    for (const kind of ["move", ...RESIZE_HANDLES] as const) {
      const others = [b!, c!].map((id) => el(h!, id).style.cssText);
      const rectsBefore = layout.panels.map((p) => ({ ...p.rect }));
      const target = kind === "move" ? el(h, a!).querySelector(".panel__header")! : el(h, a!).querySelector(`.panel__rz[data-handle="${kind}"]`)!;
      mouse(target, "mousedown", 500, 300);
      // mousedown focuses (z-order, no undo); from here on the model must stay silent.
      let notified = 0;
      const off = layout.subscribe(() => {
        notified += 1;
      });
      mouse(document, "mousemove", 540, 330);
      expect(h.shell.activeView.gestures.isActive).toBe(true);
      expect(notified).toBe(0);
      expect(layout.panels.map((p) => p.rect)).toEqual(rectsBefore);
      expect([b!, c!].map((id) => el(h!, id).style.cssText)).toEqual(others);
      expect(el(h, a!).style.transform === "" && el(h, a!).style.width === "").toBe(false);
      off();
      const depth = layout.undoDepth;
      mouse(document, "mouseup", 540, 330);
      expect(layout.undoDepth).toBe(depth + 1);
    }
  });

  it("end() commits one undo entry snapped to the 8px grid (lines at GUTTER + 8k)", () => {
    h = shell();
    h.open("AAPL G");
    const layout = h.shell.layout;
    const p = layout.panels[0]!;
    layout.commitRect(p.id, { x: 400, y: 400, w: 480, h: 320 });
    const depth = layout.undoDepth;
    drag(h, el(h, p.id).querySelector(".panel__header")!, 13, 21);
    expect(layout.undoDepth).toBe(depth + 1);
    const r = layout.getPanel(p.id)!.rect;
    expect((r.x - 4) % 8).toBe(0);
    expect((r.y - 4) % 8).toBe(0);
    expect(r).toEqual({ x: 412, y: 420, w: 480, h: 320 });
  });

  it("snap off commits unsnapped integer rects", () => {
    h = shell();
    h.open("AAPL G");
    const layout = h.shell.layout;
    const p = layout.panels[0]!;
    layout.commitRect(p.id, { x: 400, y: 400, w: 480, h: 320 });
    layout.setSnap(false);
    drag(h, el(h, p.id).querySelector(".panel__header")!, 13, 21);
    expect(layout.getPanel(p.id)!.rect).toEqual({ x: 413, y: 421, w: 480, h: 320 });
    drag(h, el(h, p.id).querySelector('.panel__rz[data-handle="se"]')!, 7, 3);
    const r = layout.getPanel(p.id)!.rect;
    expect(r).toEqual({ x: 413, y: 421, w: 487, h: 323 });
    expect(Object.values(r).every(Number.isInteger)).toBe(true);
  });

  it("the dock preview appears within 24px of an edge, and (960,-5) docks fill", () => {
    h = shell();
    h.open("AAPL G");
    const layout = h.shell.layout;
    const p = layout.panels[0]!;
    const ghost = h.shell.activeView.el.querySelector<HTMLElement>(".snap-ghost")!;
    const dock = vi.spyOn(layout, "dockPanel");
    const commit = vi.spyOn(layout, "commitRect");
    mouse(el(h, p.id).querySelector(".panel__header")!, "mousedown", 600, 400);
    mouse(document, "mousemove", 960, 300);
    expect(ghost.hidden).toBe(true);
    mouse(document, "mousemove", 10, 500);
    expect(ghost.hidden).toBe(false);
    mouse(document, "mousemove", 960, -5);
    expect(ghost.hidden).toBe(false);
    mouse(document, "mouseup", 960, -5);
    expect(ghost.hidden).toBe(true);
    expect(dock).toHaveBeenCalledWith(p.id, "fill");
    expect(commit).not.toHaveBeenCalled();
  });

  it("Esc cancels with no undo entry and restores the element", () => {
    h = shell();
    h.open("AAPL G");
    const layout = h.shell.layout;
    const p = layout.panels[0]!;
    const before = { ...p.rect };
    const depth = layout.undoDepth;
    mouse(el(h, p.id).querySelector(".panel__header")!, "mousedown", 500, 300);
    mouse(document, "mousemove", 700, 450);
    h.key({ key: "Escape" });
    mouse(document, "mouseup", 700, 450);
    expect(layout.undoDepth).toBe(depth);
    expect(layout.getPanel(p.id)!.rect).toEqual(before);
    expect(el(h, p.id).style.transform).toBe("");
  });

  it("double-click on the header maximizes and restores", () => {
    h = shell();
    h.open("AAPL G");
    const id = h.shell.layout.panels[0]!.id;
    const header = el(h, id).querySelector(".panel__header")!;
    header.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(h.shell.layout.maximizedId).toBe(id);
    expect(el(h, id).classList.contains("panel--maximized")).toBe(true);
    header.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(h.shell.layout.maximizedId).toBeUndefined();
  });

  it("resize never goes below MIN_PANEL", () => {
    h = shell();
    h.open("AAPL G");
    const id = h.shell.layout.panels[0]!.id;
    drag(h, el(h, id).querySelector('.panel__rz[data-handle="se"]')!, -3000, -3000);
    const r = h.shell.layout.getPanel(id)!.rect;
    expect(r.w).toBe(MIN_PANEL.w);
    expect(r.h).toBe(MIN_PANEL.h);
  });
});

describe("offscreen overlay and Cascade (A1)", () => {
  it("shows 'No panel is visible' after 320 ms; Arrange panels tiles with one undo entry", () => {
    vi.useFakeTimers();
    h = shell();
    three(h);
    const layout = h.shell.layout;
    for (const [i, p] of layout.panels.entries()) layout.commitRect(p.id, { x: 4000 + i * 600, y: 3000, w: 480, h: 320 });
    const overlay = h.shell.activeView.el.querySelector<HTMLElement>(".canvas-offscreen")!;
    vi.advanceTimersByTime(OFFSCREEN_CHECK_MS - 1);
    expect(overlay.hidden).toBe(true);
    vi.advanceTimersByTime(1);
    expect(overlay.hidden).toBe(false);
    expect(overlay.textContent).toContain("No panel is visible");
    const depth = layout.undoDepth;
    const arrange = [...overlay.querySelectorAll("button")].find((b) => b.textContent?.includes("Arrange panels"))!;
    arrange.click();
    expect(layout.undoDepth).toBe(depth + 1);
    vi.advanceTimersByTime(OFFSCREEN_CHECK_MS);
    expect(overlay.hidden).toBe(true);
  });

  it("Desktop ▾ → Cascade panels places cascadeRects in z order", () => {
    h = shell();
    const ids = three(h);
    const layout = h.shell.layout;
    layout.focus(ids[0]!);
    const order = layout.panelsByZ.map((p) => p.id);
    const depth = layout.undoDepth;
    h.root.querySelector<HTMLElement>('.tbtn[data-action="desktop"]')!.click();
    document.querySelector<HTMLElement>('.ui-menu__item[data-id="cascade"]')!.click();
    expect(layout.undoDepth).toBe(depth + 1);
    const want = cascadeRects(order.length, layout.canvasSize);
    expect(order.map((id) => layout.getPanel(id)!.rect)).toEqual(want);
  });
});
