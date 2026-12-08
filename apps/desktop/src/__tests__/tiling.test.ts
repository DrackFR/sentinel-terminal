// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { mockFreshness } from "../registry/mock-datahub";
import { GRID_PX, GUTTER_PX, LayoutManager, MAX_PANELS_PER_PAGE, MIN_PANEL, PRESETS, autoTile, type PanelSpec } from "../shell/layout";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
});

const spec = (code: string, extra: Partial<PanelSpec> = {}): PanelSpec => ({ commandCode: code, title: code, freshness: mockFreshness(), ...extra });

function noOverlap(m: LayoutManager): boolean {
  const ps = m.panels;
  const { width, height } = m.canvasSize;
  for (let i = 0; i < ps.length; i += 1) {
    const a = ps[i]!.rect;
    if (a.x < 0 || a.y < 0 || a.x + a.w > width || a.y + a.h > height) return false;
    for (let j = i + 1; j < ps.length; j += 1) {
      const b = ps[j]!.rect;
      if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) return false;
    }
  }
  return true;
}

describe("presets", () => {
  it("defines 16:9 notebook and 32:9 ultrawide tile templates, 12 panels per page each", () => {
    expect(PRESETS["16:9"]).toMatchObject({ label: "16:9 notebook", cols: 12, rows: 8, maxPanels: 12 });
    expect(PRESETS["32:9"]).toMatchObject({ label: "32:9 ultrawide", cols: 24, rows: 6, maxPanels: 12 });
    expect(PRESETS["32:9"].cols / PRESETS["32:9"].rows).toBeGreaterThan(PRESETS["16:9"].cols / PRESETS["16:9"].rows);
  });

  it("auto-tiles 1..12 panels without overlap or gaps in both presets", () => {
    for (const id of ["16:9", "32:9"] as const) {
      const { cols, rows, maxPanels } = PRESETS[id];
      for (let n = 1; n <= maxPanels; n += 1) {
        const rects = autoTile(n, cols, rows);
        expect(rects).toHaveLength(n);
        expect(rects.reduce((a, r) => a + r.w * r.h, 0), `${id} n=${n}`).toBe(cols * rows);
      }
    }
  });

  it("opens 12 panels on either preset and refuses the 13th", () => {
    for (const preset of ["32:9", "16:9"] as const) {
      const m = new LayoutManager({ preset });
      for (let i = 0; i < MAX_PANELS_PER_PAGE; i += 1) expect(m.openPanel(spec(`P${i}`))).toBeDefined();
      expect(m.openPanel(spec("X"))).toBeUndefined();
      expect(m.panels).toHaveLength(12);
      expect(m.undoDepth).toBe(12);
    }
  });

  it("tile(preset) re-tiles every panel without overlap inside the canvas and is one undo entry", () => {
    const m = new LayoutManager({ preset: "32:9" });
    for (let i = 0; i < 8; i += 1) m.openPanel(spec(`P${i}`));
    const depth = m.undoDepth;
    expect(m.tile("16:9")).toBe(true);
    expect(m.preset.id).toBe("16:9");
    expect(m.panels).toHaveLength(8);
    expect(noOverlap(m)).toBe(true);
    expect(m.undoDepth).toBe(depth + 1);
    expect(m.tile("16:9")).toBe(false); // unchanged: no entry
    m.undo();
    expect(m.preset.id).toBe("32:9");
    expect(m.panels).toHaveLength(8);
  });
});

describe("panel open / focus / move / resize", () => {
  it("opens panels and focuses the newest; click focuses", () => {
    h = makeShell();
    h.open("AAPL DES");
    h.open("MOST");
    const [a, b] = h.shell.layout.panels;
    expect(h.shell.layout.focusedPanelId).toBe(b?.id);
    const els = h.root.querySelectorAll<HTMLElement>(".panel");
    expect(els).toHaveLength(2);
    expect(els[1]?.classList.contains("panel--focused")).toBe(true);
    els[0]?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(h.shell.layout.focusedPanelId).toBe(a?.id);
    expect(els[0]?.classList.contains("panel--focused")).toBe(true);
    expect(els[1]?.classList.contains("panel--focused")).toBe(false);
  });

  it("Tab / Shift+Tab cycle panel focus", () => {
    h = makeShell();
    h.open("MOST");
    h.open("WEI");
    h.open("TOP");
    const ids = h.shell.layout.panels.map((p) => p.id);
    expect(h.shell.layout.focusedPanelId).toBe(ids[2]);
    h.key({ key: "Tab" });
    expect(h.shell.layout.focusedPanelId).toBe(ids[0]);
    h.key({ key: "Tab", shiftKey: true });
    expect(h.shell.layout.focusedPanelId).toBe(ids[2]);
  });

  it("Shift+Arrow moves 8px from the current position (overlap allowed); clamped at the canvas edge", () => {
    const m = new LayoutManager({ preset: "32:9" });
    m.openPanel(spec("A"));
    m.openPanel(spec("B"));
    const [a, b] = m.panels;
    const ra = { ...a!.rect };
    const rb = { ...b!.rect };
    expect(m.movePanel(a!.id, "right")).toBe(true);
    expect(a!.rect).toEqual({ ...ra, x: ra.x + GRID_PX });
    expect(b!.rect).toEqual(rb); // neighbours never move
    expect(m.movePanel(a!.id, "right", true)).toBe(true);
    expect(a!.rect.x).toBe(m.canvasSize.width - GUTTER_PX - a!.rect.w); // overlaps B: allowed
    expect(m.movePanel(a!.id, "right", true)).toBe(false); // already at the edge
  });

  it("Ctrl+Shift+Arrow moves a panel to the canvas edge minus GUTTER_PX via the keyboard", () => {
    h = makeShell();
    h.open("MOST");
    const id = h.shell.layout.focusedPanelId!;
    const p = h.shell.layout.getPanel(id)!;
    h.key({ key: "ArrowRight", shiftKey: true });
    expect(p.rect.x).toBe(GUTTER_PX + GRID_PX);
    h.key({ key: "ArrowLeft", shiftKey: true, ctrlKey: true });
    expect(p.rect.x).toBe(GUTTER_PX);
    h.key({ key: "ArrowDown", shiftKey: true, ctrlKey: true });
    expect(p.rect.y).toBe(h.shell.layout.canvasSize.height - GUTTER_PX - p.rect.h);
  });

  it("Alt+Arrow resizes by 8px (right/down grow, left/up shrink); Alt+Shift+Arrow expands to the canvas edge", () => {
    const m = new LayoutManager({ preset: "32:9" });
    m.openPanel(spec("A"));
    const p = m.panels[0]!;
    const r0 = { ...p.rect };
    expect(r0).toMatchObject({ x: GUTTER_PX, y: GUTTER_PX });
    expect(m.resizePanel(p.id, "left")).toBe(true); // shrink width
    expect(p.rect.w).toBe(r0.w - GRID_PX);
    expect(m.resizePanel(p.id, "right")).toBe(true); // grow back
    expect(p.rect.w).toBe(r0.w);
    m.resizePanel(p.id, "up");
    m.resizePanel(p.id, "up");
    expect(p.rect.h).toBe(r0.h - 2 * GRID_PX);
    m.resizePanel(p.id, "down", true);
    expect(p.rect.h).toBe(m.canvasSize.height - GUTTER_PX - p.rect.y);
    m.resizePanel(p.id, "right", true);
    expect(p.rect.x + p.rect.w).toBe(m.canvasSize.width - GUTTER_PX);
    expect(noOverlap(m)).toBe(true);
  });

  it("Alt+Arrow resize works through the keyboard and never shrinks below MIN_PANEL", () => {
    h = makeShell();
    h.open("MOST");
    h.open("WEI");
    const m = h.shell.layout;
    m.focus(m.panels[0]!.id);
    const w0 = m.panels[0]!.rect.w;
    h.key({ key: "ArrowRight", altKey: true });
    expect(m.panels[0]!.rect.w).toBe(w0 + GRID_PX);
    h.key({ key: "ArrowLeft", altKey: true });
    expect(m.panels[0]!.rect.w).toBe(w0);
    for (let i = 0; i < 200; i += 1) m.resizePanel(m.panels[0]!.id, "left");
    expect(m.panels[0]!.rect.w).toBe(MIN_PANEL.w);
  });
});

describe("double-Esc close and undo", () => {
  it("double Esc within 350 ms closes the focused panel; single Esc does not", () => {
    h = makeShell();
    h.open("MOST");
    h.open("WEI");
    h.key({ key: "Escape" });
    expect(h.shell.layout.panels).toHaveLength(2);
    h.clock.t += 349;
    h.key({ key: "Escape" });
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["MOST"]);
    expect(h.root.querySelectorAll(".panel")).toHaveLength(1);
  });

  it("auto-repeat Escape keydowns (repeat: true) never count as the second tap", () => {
    h = makeShell();
    h.open("MOST");
    h.open("WEI");
    h.key({ key: "Escape" });
    h.clock.t += 50;
    h.key({ key: "Escape", repeat: true });
    h.key({ key: "Escape", repeat: true });
    expect(h.shell.layout.panels).toHaveLength(2);
    h.clock.t += 50;
    h.key({ key: "Escape" }); // a genuine second press still closes
    expect(h.shell.layout.panels).toHaveLength(1);
  });

  it("two Escapes more than 350 ms apart do not close", () => {
    h = makeShell();
    h.open("MOST");
    h.key({ key: "Escape" });
    h.clock.t += 351;
    h.key({ key: "Escape" });
    expect(h.shell.layout.panels).toHaveLength(1);
    h.clock.t += 100;
    h.key({ key: "Escape" }); // pairs with the previous tap
    expect(h.shell.layout.panels).toHaveLength(0);
  });

  it("Ctrl+Z undoes a panel close, a move and a resize", () => {
    h = makeShell();
    h.open("MOST");
    h.open("WEI");
    const m = h.shell.layout;
    const before = JSON.stringify(m.panels);
    h.key({ key: "Escape" });
    h.clock.t += 10;
    h.key({ key: "Escape" });
    expect(m.panels).toHaveLength(1);
    const ev = h.key({ key: "z", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(true);
    expect(JSON.stringify(m.panels)).toBe(before);
    expect(h.root.querySelectorAll(".panel")).toHaveLength(2);
    m.focus(m.panels[0]!.id);
    const rect = { ...m.panels[0]!.rect };
    h.key({ key: "ArrowLeft", altKey: true });
    expect(m.panels[0]!.rect).not.toEqual(rect);
    h.key({ key: "z", metaKey: true });
    expect(m.panels[0]!.rect).toEqual(rect);
  });

  it("undo with an empty stack is a no-op", () => {
    expect(new LayoutManager().undo()).toBe(false);
  });
});

describe("ticker-group propagation", () => {
  it("propagates symbol/figi across the same group only (A/B/C/None)", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const a1 = m.openPanel(spec("G", { group: "A", symbol: "AAPL", figi: "BBGAAPL00001" }))!;
    const a2 = m.openPanel(spec("DES", { group: "A" }))!;
    const b1 = m.openPanel(spec("G", { group: "B", symbol: "MSFT", figi: "BBGMSFT00001" }))!;
    const n1 = m.openPanel(spec("G", { group: "None", symbol: "NVDA", figi: "BBGNVDA00001" }))!;
    expect(a2.symbol).toBe("AAPL"); // joins group A and adopts its symbol
    m.setSymbol(a1.id, "BBGTSLA00001", "TSLA");
    expect([a1.symbol, a2.symbol]).toEqual(["TSLA", "TSLA"]);
    expect(a2.figi).toBe("BBGTSLA00001");
    expect(b1.symbol).toBe("MSFT");
    expect(n1.symbol).toBe("NVDA");
    // Group C starts empty; None never syncs.
    const c1 = m.openPanel(spec("N", { group: "C", symbol: "SPY", figi: "BBGSPY000001" }))!;
    const c2 = m.openPanel(spec("QM", { group: "C" }))!;
    expect(c2.symbol).toBe("SPY");
    m.setSymbol(n1.id, "BBGXOM000001", "XOM");
    expect([a1.symbol, b1.symbol, c1.symbol]).toEqual(["TSLA", "MSFT", "SPY"]);
  });

  it("assigning an existing panel to a group syncs it and is undoable", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const a = m.openPanel(spec("G", { group: "A", symbol: "AAPL", figi: "BBGAAPL00001" }))!;
    const b = m.openPanel(spec("DES", { group: "None", symbol: "KO", figi: "BBGKO0000001" }))!;
    m.setGroup(b.id, "A");
    expect([b.group, b.symbol]).toEqual(["A", "AAPL"]);
    m.setSymbol(b.id, "BBGPEP000001", "PEP");
    expect(a.symbol).toBe("PEP");
    m.setGroup(b.id, "None");
    m.setSymbol(b.id, "BBGMCD000001", "MCD");
    expect(a.symbol).toBe("PEP");
  });

  it("the link-group menu in the UI sets A / B / None and syncs headers", () => {
    // SPEC-0020 §4.6: the header's cycling group button became a link square opening a None/A/B/C/D menu.
    h = makeShell();
    h.open("AAPL G");
    h.open("MSFT DES");
    const root = h.root;
    const links = () => root.querySelectorAll<HTMLButtonElement>(".panel__link");
    const pick = (i: number, group: string): void => {
      links()[i]?.click();
      document.querySelector<HTMLButtonElement>(`.ui-menu__item[data-id="group-${group}"]`)?.click();
    };
    expect(links()[0]?.classList.contains("is-a")).toBe(false);
    pick(0, "A");
    expect(h.shell.layout.panels[0]?.group).toBe("A");
    expect(links()[0]?.classList.contains("is-a")).toBe(true);
    pick(1, "B");
    expect(h.shell.layout.panels[1]?.group).toBe("B");
    pick(0, "None");
    expect(h.shell.layout.panels[0]?.group).toBe("None");
    expect(links()[0]?.classList.contains("is-a")).toBe(false);
  });
});

describe("canvas zoom and presets in the shell", () => {
  it("Ctrl+Alt+Up/Down steps the canvas zoom within bounds", () => {
    // SPEC-0020 §4.5: the top bar scale (Ctrl+Alt+Up/Down) became the launchpad zoom.
    h = makeShell();
    h.open("AAPL G");
    expect(h.shell.layout.zoom).toBe(1);
    h.key({ key: "ArrowUp", ctrlKey: true, altKey: true });
    expect(h.shell.layout.zoom).toBe(1.15);
    for (let i = 0; i < 10; i += 1) h.key({ key: "ArrowUp", ctrlKey: true, altKey: true });
    expect(h.shell.layout.zoom).toBe(1.5);
    h.key({ key: "ArrowDown", ctrlKey: true, altKey: true });
    expect(h.shell.layout.zoom).toBe(1.3);
    expect(h.root.querySelector<HTMLElement>(".canvas")?.style.getPropertyValue("transform")).toBe("scale(1.3)");
  });

  it("the Desktop preset menu switches the tile preset", () => {
    // SPEC-0020 §4.5: the preset buttons became the toolbar's Desktop ▾ menu.
    h = makeShell("32:9");
    h.open("AAPL G");
    h.root.querySelector<HTMLButtonElement>('.tbtn[data-action="desktop"]')?.click();
    document.querySelector<HTMLButtonElement>('.ui-menu__item[data-id="preset:16:9"]')?.click();
    expect(h.shell.layout.preset.id).toBe("16:9");
  });
});

describe("tile round trips keep every panel", () => {
  it("tile 32:9 -> 16:9 -> 32:9 keeps all panels and undo restores the saved rectangles", () => {
    const m = new LayoutManager({ preset: "32:9" });
    for (let i = 0; i < 9; i += 1) m.openPanel(spec(`P${i}`));
    m.movePanel(m.panels[2]!.id, "right");
    const before = JSON.stringify(m.panels);
    m.tile("16:9");
    expect(m.panels).toHaveLength(9);
    expect(noOverlap(m)).toBe(true);
    m.tile("32:9");
    expect(m.panels).toHaveLength(9);
    expect(noOverlap(m)).toBe(true);
    m.undo();
    m.undo();
    expect(JSON.stringify(m.panels)).toBe(before);
  });

  it("panels opened after a tile are kept; undo restores the preset", () => {
    const m = new LayoutManager({ preset: "32:9" });
    for (let i = 0; i < 8; i += 1) m.openPanel(spec(`P${i}`));
    m.tile("16:9");
    m.closePanel(m.panels[0]!.id);
    m.openPanel(spec("NEW"));
    m.tile("32:9");
    expect(m.panels.map((p) => p.commandCode).sort()).toEqual(["NEW", "P1", "P2", "P3", "P4", "P5", "P6", "P7"].sort());
    expect(noOverlap(m)).toBe(true);
    m.tile("16:9");
    m.undo();
    expect(m.preset.id).toBe("32:9");
    expect(m.panels).toHaveLength(8);
  });

  it("every panel follows ticker-group propagation across tiles", () => {
    const m = new LayoutManager({ preset: "32:9" });
    for (let i = 0; i < 7; i += 1) m.openPanel(spec(`P${i}`, { group: "A", symbol: "AAPL", figi: "BBGAAPL00001" }));
    m.tile("16:9");
    m.setSymbol(m.panels[0]!.id, "BBGMSFT00001", "MSFT");
    m.tile("32:9");
    expect(m.panels.every((p) => p.symbol === "MSFT")).toBe(true);
  });

  it("the UI Desktop preset menu round-trips 16:9 -> 32:9 without losing panels", () => {
    // Replaces "UI preset buttons round-trip without losing panels": no panel is parked any more,
    // so all 8 stay rendered on both presets.
    h = makeShell("32:9");
    for (const l of ["MOST", "WEI", "TOP", "MECO", "N", "ECAL", "AAPL G", "MSFT DES"]) h.open(l);
    const pick = (id: string): void => {
      h!.root.querySelector<HTMLButtonElement>('.tbtn[data-action="desktop"]')?.click();
      document.querySelector<HTMLButtonElement>(`.ui-menu__item[data-id="preset:${id}"]`)?.click();
    };
    pick("16:9");
    expect(h.shell.layout.preset.id).toBe("16:9");
    expect(h.root.querySelectorAll(".canvas > .panel")).toHaveLength(8);
    pick("32:9");
    expect(h.shell.layout.preset.id).toBe("32:9");
    expect(h.root.querySelectorAll(".canvas > .panel")).toHaveLength(8);
    expect(h.shell.layout.panels).toHaveLength(8);
  });
});

describe("ticker-group seeding", () => {
  it("a symbol-bearing panel joining group A seeds existing blank members (setGroup)", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const qm = m.openPanel(spec("QM", { group: "A" }))!;
    const blank2 = m.openPanel(spec("WEI", { group: "A" }))!;
    const g = m.openPanel(spec("G", { group: "None", symbol: "AAPL", figi: "BBGAAPL00001" }))!;
    expect(qm.symbol).toBeUndefined();
    m.setGroup(g.id, "A");
    expect([qm.symbol, qm.figi, blank2.symbol, blank2.figi]).toEqual(["AAPL", "BBGAAPL00001", "AAPL", "BBGAAPL00001"]);
  });

  it("opening `AAPL G` directly into group A seeds the blank QM", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const qm = m.openPanel(spec("QM", { group: "A" }))!;
    m.openPanel(spec("G", { group: "A", symbol: "AAPL", figi: "BBGAAPL00001" }));
    expect([qm.symbol, qm.figi]).toEqual(["AAPL", "BBGAAPL00001"]);
  });
});
