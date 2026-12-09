// @vitest-environment jsdom
// SPEC-0020 §4.5 pointer gestures on the launchpad and the A1 geometry wiring: header move, 8 resize
// handles, snap, dock zones, Esc, maximize, MIN_PANEL, the all-offscreen overlay, Cascade panels,
// host resize and undo/redo on a locked page.
// A1 source: PersonalBB P-25 (semantics)
import { afterEach, describe, expect, it, vi } from "vitest";
import { COMMANDS } from "../command-bar/catalog";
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

function drag(from: Element, dx: number, dy: number, x0 = 500, y0 = 300): void {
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
    drag(el(h, p.id).querySelector(".panel__header")!, 13, 21);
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
    drag(el(h, p.id).querySelector(".panel__header")!, 13, 21);
    expect(layout.getPanel(p.id)!.rect).toEqual({ x: 413, y: 421, w: 480, h: 320 });
    drag(el(h, p.id).querySelector('.panel__rz[data-handle="se"]')!, 7, 3);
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
    drag(el(h, id).querySelector('.panel__rz[data-handle="se"]')!, -3000, -3000);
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

describe("launchpad toolbar through DOM events (§4.5)", () => {
  const tb = (x: Harness): HTMLElement => x.root.querySelector<HTMLElement>(".lp-toolbar")!;
  const btn = (x: Harness, label: string): HTMLButtonElement =>
    [...tb(x).querySelectorAll<HTMLButtonElement>("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent ?? "").startsWith(label))!;
  const item = (id: string): HTMLElement => document.querySelector<HTMLElement>(`.ui-menu__item[data-id="${id}"]`)!;
  const button = (text: string): HTMLButtonElement => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === text)!;

  it("Save screen, then Screens: load into page (one undo entry) or open in a new tab", () => {
    h = shell();
    h.open("AAPL DES");
    h.open("MSFT G");
    btn(h, "Save screen").click();
    const input = document.querySelector<HTMLInputElement>(".save-screen input")!;
    input.value = "Desk A";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    button("Save").click();
    expect(h.shell.tabs.screens.map((s) => s.name)).toEqual(["Desk A"]);
    h.shell.layout.closePanel(h.shell.layout.panels[0]!.id);
    const depth = h.shell.layout.undoDepth;
    btn(h, "Screens").click();
    item("load:Desk A").click();
    expect(h.shell.layout.undoDepth).toBe(depth + 1);
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["DES", "G"]);
    const tabs = h.shell.tabs.tabs.length;
    btn(h, "Screens").click();
    item("tab:Desk A").click();
    expect(h.shell.tabs.tabs.length).toBe(tabs + 1);
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["DES", "G"]);
  });

  it("Add component filters all commands, shows Widget/Placeholder and adopts the focused security", () => {
    h = shell();
    h.open("AAPL DES");
    btn(h, "Add component").click();
    const picker = document.querySelector<HTMLElement>(".picker")!;
    expect(picker.querySelector(".picker__count")?.textContent).toBe(`${COMMANDS.length} of ${COMMANDS.length} functions`);
    expect(new Set([...picker.querySelectorAll(".picker__row .ui-chip--tag")].map((c) => c.textContent))).toEqual(new Set(["Placeholder"]));
    const input = picker.querySelector<HTMLInputElement>("input")!;
    input.value = "G";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    picker.querySelector<HTMLElement>('.picker__row[data-code="G"]')!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 }));
    const opened = h.shell.layout.panels[1]!;
    expect([opened.commandCode, opened.symbol]).toEqual(["G", "AAPL"]);
  });

  it("undo/redo are disabled at depth 0 and work by click", () => {
    h = shell();
    expect(btn(h, "Undo").disabled).toBe(true);
    expect(btn(h, "Redo").disabled).toBe(true);
    h.open("AAPL DES");
    h.shell.layout.commitRect(h.shell.layout.panels[0]!.id, { x: 400, y: 400, w: 480, h: 320 });
    expect(btn(h, "Undo").disabled).toBe(false);
    btn(h, "Undo").click();
    expect(btn(h, "Redo").disabled).toBe(false);
    btn(h, "Redo").click();
    expect(h.shell.layout.panels[0]!.rect).toEqual({ x: 400, y: 400, w: 480, h: 320 });
  });

  it("Page menu adds up to 8 pages, renames, and deletes with confirm", () => {
    h = shell();
    for (let i = 0; i < 9; i += 1) {
      btn(h, "Page").click();
      const add = item("add");
      if (add.getAttribute("aria-disabled") === "true") {
        h.key({ key: "Escape" });
        break;
      }
      add.click();
    }
    expect(h.shell.tabs.activeTab.pages).toHaveLength(8);
    expect(btn(h, "Page").textContent).toContain("of 8");
    btn(h, "Page").click();
    item("rename").click();
    const input = document.querySelector<HTMLInputElement>(".ui-popover input")!;
    input.value = "Rates";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(h.shell.tabs.activePage.name).toBe("Rates");
    btn(h, "Page").click();
    item("delete").click();
    button("Delete page").click();
    expect(h.shell.tabs.activeTab.pages).toHaveLength(7);
  });

  it("Lock, Snap, Desktop preset, zoom and the panel count", () => {
    h = shell();
    h.open("AAPL DES");
    h.open("MSFT DES");
    expect(tb(h).querySelector(".count")?.textContent).toBe("2 panels");
    btn(h, "Lock layout").click();
    expect(h.shell.layout.locked).toBe(true);
    expect(h.shell.layout.commitRect(h.shell.layout.panels[0]!.id, { x: 800, y: 400, w: 480, h: 320 })).toBe(false);
    btn(h, "Lock layout").click();
    btn(h, "Snap 8px").click();
    expect(h.shell.layout.snap).toBe(false);
    const desktop = h.root.querySelector<HTMLElement>('.tbtn[data-action="desktop"]')!;
    expect(desktop.textContent).toContain("Desktop 16:9");
    desktop.click();
    item("preset:32:9").click();
    expect(h.shell.layout.preset.id).toBe("32:9");
    expect(desktop.textContent).toContain("Ultrawide 32:9");
    h.root.querySelector<HTMLElement>('.tbtn[data-action="zoom"]')!.click();
    item("zoom:1.15").click();
    expect(h.shell.layout.zoom).toBe(1.15);
    expect(h.root.querySelector('.tbtn[data-action="zoom"]')?.textContent).toContain("115%");
  });

  it("a locked page refuses Ctrl+Z / Ctrl+Y and disables the undo and redo buttons", () => {
    h = shell();
    h.open("AAPL DES");
    h.open("MSFT DES");
    const m = h.shell.layout;
    const id = m.panels[0]!.id;
    expect(m.commitRect(id, { x: 400, y: 400, w: 480, h: 320 })).toBe(true);
    expect(btn(h, "Undo").disabled).toBe(false);
    btn(h, "Lock layout").click();
    expect(btn(h, "Undo").disabled).toBe(true);
    expect(btn(h, "Redo").disabled).toBe(true);
    h.key({ key: "z", ctrlKey: true });
    expect(m.getPanel(id)!.rect).toEqual({ x: 400, y: 400, w: 480, h: 320 });
    expect(m.panels).toHaveLength(2);
    btn(h, "Undo").click();
    expect(m.getPanel(id)!.rect).toEqual({ x: 400, y: 400, w: 480, h: 320 });
    btn(h, "Lock layout").click();
    expect(btn(h, "Undo").disabled).toBe(false);
    h.key({ key: "z", ctrlKey: true });
    expect(m.getPanel(id)!.rect).not.toEqual({ x: 400, y: 400, w: 480, h: 320 });
    btn(h, "Lock layout").click();
    h.key({ key: "y", ctrlKey: true });
    expect(m.getPanel(id)!.rect).not.toEqual({ x: 400, y: 400, w: 480, h: 320 });
    expect(m.redoDepth).toBe(1);
  });

  it("the canvas follows a host resize: dock, placement and the offscreen check use the new size", () => {
    vi.useFakeTimers();
    const host = { width: 1600, height: 820 };
    h = makeShell("16:9", {
      measureHost: () => ({ ...host }),
      raf: (cb) => {
        cb(0);
        return 0;
      },
    });
    h.shell.layout.setZoom(1);
    h.open("AAPL DES");
    const m = h.shell.layout;
    expect(m.canvasSize).toEqual({ width: 1600, height: 820 });
    host.width = 1920;
    host.height = 1000;
    window.dispatchEvent(new Event("resize"));
    expect(m.canvasSize).toEqual({ width: 1920, height: 1000 });
    expect(m.dockPanel(m.panels[0]!.id, "fill")).toBe(true);
    expect(m.panels[0]!.rect).toEqual({ x: 4, y: 4, w: 1912, h: 992 });
    host.width = 1280;
    host.height = 700;
    window.dispatchEvent(new Event("resize"));
    vi.advanceTimersByTime(OFFSCREEN_CHECK_MS + 10);
    expect(m.canvasSize).toEqual({ width: 1280, height: 700 });
    // After destroy the listener is gone: a later resize changes nothing and throws nothing.
    h.destroy();
    h = undefined;
    host.width = 1700;
    expect(() => window.dispatchEvent(new Event("resize"))).not.toThrow();
    expect(m.canvasSize).toEqual({ width: 1280, height: 700 });
  });

  it("with ResizeObserver the canvas host is observed, re-measured on change and disconnected on destroy", () => {
    const observers: { cb: () => void; observed: Element[]; disconnected: boolean }[] = [];
    class FakeRO {
      readonly rec: { cb: () => void; observed: Element[]; disconnected: boolean };
      constructor(cb: () => void) {
        this.rec = { cb, observed: [], disconnected: false };
        observers.push(this.rec);
      }
      observe(t: Element): void {
        this.rec.observed.push(t);
      }
      unobserve(): void {}
      disconnect(): void {
        this.rec.disconnected = true;
      }
    }
    vi.stubGlobal("ResizeObserver", FakeRO);
    try {
      const host = { width: 1600, height: 820 };
      h = makeShell("16:9", { measureHost: () => ({ ...host }) });
      const m = h.shell.layout;
      const ro = observers.find((o) => o.observed.some((e) => e === h!.shell.activeView.el))!;
      expect(ro).toBeDefined();
      host.width = 1920;
      host.height = 1000;
      ro.cb();
      expect(m.canvasSize).toEqual({ width: 1920, height: 1000 });
      h.destroy();
      h = undefined;
      expect(ro.disconnected).toBe(true);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("WS opens the launchpad control panel: no badge, counts toward 12", () => {
    h = shell();
    for (let i = 0; i < 11; i += 1) h.open("AAPL DES");
    h.open("WS");
    expect(h.shell.layout.panels).toHaveLength(12);
    const ws = h.root.querySelector<HTMLElement>(".panel--system")!;
    expect(ws.querySelector(".freshness-badge")).toBeNull();
    expect(ws.querySelector(".ws-row")).not.toBeNull();
    expect(h.shell.executeInput("MSFT DES")).toBeDefined();
  });
});
