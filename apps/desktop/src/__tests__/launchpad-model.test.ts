// @vitest-environment jsdom
// SPEC-0020 §7 launchpad model: exact A1 geometry vectors (pure geometry.ts) and the LayoutManager contract.
import { describe, expect, it } from "vitest";
import { mockFreshness } from "../registry/mock-datahub";
import { pendingFreshness } from "../shell/FreshnessBadge";
import { LayoutManager, MAX_PANELS_PER_PAGE, type PanelSpec } from "../shell/layout";
import {
  DEFAULT_CANVAS,
  DOCK_ZONES,
  placeRect,
  anyVisible,
  cascadeRects,
  clampMove,
  defaultPanelSize,
  dockRect,
  dockZoneAt,
  magnetMove,
  magnetResize,
  repairRects,
  resizeRect,
  sanitizeRect,
  snapMove,
  snapResize,
  usableCanvas,
} from "../shell/geometry";
import { makeShell } from "./ui-helpers";

const C = { width: 1600, height: 900 };
const D = { width: 1920, height: 1000 };
const R = (x: number, y: number, w: number, h: number) => ({ x, y, w, h });

describe("geometry.ts (A1 vectors)", () => {
  it("clampMove", () => {
    expect(clampMove(R(-50, 2000, 400, 300), C)).toEqual(R(0, 600, 400, 300));
  });

  it("magnetMove: beside with gutter, flush alignment, canvas margin, level check", () => {
    const o = R(100, 100, 400, 300);
    expect(magnetMove(R(506, 120, 300, 200), [o], C).rect).toEqual(R(504, 120, 300, 200));
    expect(magnetMove(R(503, 106, 300, 200), [o], C).rect).toEqual(R(504, 100, 300, 200));
    expect(magnetMove(R(7, 600, 300, 200), [], C).rect.x).toBe(4);
    expect(magnetMove(R(900, 600, 300, 200), [o], C).rect).toEqual(R(900, 600, 300, 200));
    expect(magnetMove(R(506, 700, 300, 150), [o], C).rect.x).toBe(506);
  });

  it("snapMove: grid, magnet beats grid, snap off", () => {
    expect(snapMove(R(13, 13, 300, 200), [], C, true)).toEqual(R(12, 12, 300, 200));
    expect(snapMove(R(10, 10, 300, 200), [], C, true)).toEqual(R(4, 4, 300, 200));
    expect(snapMove(R(8, 300, 300, 200), [], C, true).x).toBe(4);
    expect(snapMove(R(21, 300, 300, 200), [], C, true).x).toBe(20);
    expect(snapMove(R(506, 121, 300, 200), [R(100, 100, 400, 300)], C, true)).toEqual(R(504, 124, 300, 200));
    expect(snapMove(R(13.4, -7, 300, 200), [], C, false)).toEqual(R(13, 0, 300, 200));
  });

  it("resizeRect edge model", () => {
    const s = R(200, 200, 400, 300);
    expect(resizeRect(s, "w", -50, 0, C)).toEqual(R(150, 200, 450, 300));
    expect(resizeRect(s, "nw", 500, 500, C)).toEqual(R(400, 380, 200, 120));
    expect(resizeRect(s, "se", 5000, 5000, C)).toEqual(R(200, 200, 1400, 700));
    expect(resizeRect(s, "n", 0, -500, C)).toEqual(R(200, 0, 400, 500));
  });

  it("magnetResize and snapResize", () => {
    expect(magnetResize(R(200, 200, 494, 300), "e", [R(700, 200, 300, 300)], C).rect).toEqual(R(200, 200, 496, 300));
    expect(snapResize(R(200, 200, 400, 300), "se", 13, -5, [], C, true)).toEqual(R(200, 200, 412, 292));
  });

  it("dockRect on D", () => {
    expect(dockRect("left", D)).toEqual(R(4, 4, 954, 992));
    expect(dockRect("right", D)).toEqual(R(962, 4, 954, 992));
    expect(dockRect("top", D)).toEqual(R(4, 4, 1912, 494));
    expect(dockRect("bottom", D)).toEqual(R(4, 502, 1912, 494));
    expect(dockRect("top-left", D)).toEqual(R(4, 4, 954, 494));
    expect(dockRect("bottom-right", D)).toEqual(R(962, 502, 954, 494));
    expect(dockRect("fill", D)).toEqual(R(4, 4, 1912, 992));
  });

  it("dockZoneAt on D", () => {
    const z = (x: number, y: number) => dockZoneAt(x, y, D);
    expect([z(2, 450), z(1919, 450), z(960, 10), z(960, 1001)]).toEqual(["left", "right", "top", "bottom"]);
    expect(z(960, -5)).toBe("fill");
    expect([z(3, 40), z(1800, 0), z(0, 990), z(1920, 1000)]).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);
    expect([z(230, 10), z(231, 10)]).toEqual(["top-left", "top"]);
    expect([z(24, 500), z(25, 500)]).toEqual(["left", null]);
    expect([z(40, 450), z(960, 500)]).toEqual([null, null]);
  });

  it("defaultPanelSize", () => {
    expect(defaultPanelSize(D)).toEqual({ w: 632, h: 488 });
    expect(defaultPanelSize({ width: 1024, height: 600 })).toEqual({ w: 336, h: 288 });
    expect(defaultPanelSize({ width: 400, height: 200 })).toEqual({ w: 200, h: 120 });
  });

  it("cascadeRects", () => {
    const a = cascadeRects(12, D);
    expect(a).toEqual(Array.from({ length: 12 }, (_, i) => R(4 + 24 * i, 4 + 24 * i, 1056, 600)));
    const b = cascadeRects(12, { width: 1024, height: 600 });
    expect(b.map((r) => [r.x, r.y])).toEqual([...Array.from({ length: 10 }, (_, i) => [4 + 24 * i, 4 + 24 * i]), [4, 4], [28, 28]]);
    expect(b[9]).toEqual(R(220, 220, 560, 360));
  });

  it("sanitizeRect rejects corrupt or unreachable rects", () => {
    const bad: unknown[] = [
      R(10, 10, -1, -1),
      R(10, 10, 0, 300),
      R(10, 10, 16, 300),
      R(Number.NaN, 10, 300, 300),
      R(10, 10, Number.POSITIVE_INFINITY, 300),
      { x: "0", y: 0, w: 300, h: 300 },
      null,
      undefined,
      7,
      R(-600, 200, 500, 400),
      R(-490, 0, 500, 400),
      R(20000, 0, 500, 400),
    ];
    for (const b of bad) expect(sanitizeRect(b), JSON.stringify(b)).toBeNull();
  });

  it("sanitizeRect repairs usable rects", () => {
    expect(sanitizeRect(R(-100, 0, 500, 400))).toEqual(R(0, 0, 500, 400));
    expect(sanitizeRect(R(12.6, 7.4, 150.2, 100))).toEqual(R(13, 7, 200, 120));
    expect(sanitizeRect(R(0, 0, 99999, 500))).toEqual(R(0, 0, 16384, 500));
    expect(sanitizeRect(R(16000, 0, 640, 480))).toEqual(R(15744, 0, 640, 480));
    expect(sanitizeRect(R(100, 100, 640, 480))).toEqual(R(100, 100, 640, 480));
  });

  it("repairRects: repaired indexes and fresh fallback objects", () => {
    const shared = R(4, 4, 632, 488);
    const seen: number[] = [];
    const out = repairRects([R(1, 1, -1, -1), R(100, 100, 640, 480), { x: "0" }], (_i, accepted) => {
      seen.push(accepted.length);
      return shared;
    });
    expect(out.repaired).toEqual([0, 2]);
    expect(seen).toEqual([0, 2]);
    expect(out.rects[0]).toEqual(shared);
    expect(out.rects[0]).not.toBe(shared);
    expect(out.rects[2]).not.toBe(out.rects[0]);
  });

  it("usableCanvas", () => {
    expect(usableCanvas({ width: 1920, height: 1000 })).toEqual({ size: { width: 1920, height: 1000 }, measured: true });
    expect(usableCanvas({ width: 8, height: 8 }, { width: 1400, height: 930 })).toEqual({ size: { width: 1400, height: 850 }, measured: false });
    expect(usableCanvas({ width: 0, height: 0 })).toEqual({ size: DEFAULT_CANVAS, measured: false });
    expect(usableCanvas({ width: Number.NaN, height: 900 }, { width: 1000, height: 780 })).toEqual({
      size: { width: 1000, height: 700 },
      measured: false,
    });
  });

  it("anyVisible", () => {
    const v = R(0, 0, 1920, 1000);
    expect(anyVisible([R(2000, 4, 632, 488)], v)).toBe(false);
    expect(anyVisible([R(1900, 4, 632, 488)], v)).toBe(false);
    expect(anyVisible([R(1896, 4, 632, 488)], v)).toBe(true);
    expect(anyVisible([], v)).toBe(false);
  });
});

// --- LayoutManager (§4.5) -----------------------------------------------------
const spec = (code: string, extra: Partial<PanelSpec> = {}): PanelSpec => ({ commandCode: code, title: code, freshness: mockFreshness(), ...extra });

function page(n: number, preset: "16:9" | "32:9" = "16:9"): LayoutManager {
  const m = new LayoutManager({ preset, canvas: D });
  for (let i = 0; i < n; i += 1) m.openPanel(spec(`P${i}`));
  return m;
}

function overlapFreeCover(m: LayoutManager): boolean {
  const ps = m.panels.map((p) => p.rect);
  for (let i = 0; i < ps.length; i += 1) {
    const a = ps[i]!;
    if (a.x < 0 || a.y < 0 || a.x + a.w > D.width || a.y + a.h > D.height) return false;
    for (let j = i + 1; j < ps.length; j += 1) {
      const b = ps[j]!;
      if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) return false;
    }
  }
  return true;
}

describe("LayoutManager (launchpad page model)", () => {
  it("placement is deterministic: the eight-open vector on D", () => {
    const pos = (m: LayoutManager) => m.panels.map((p) => [p.rect.x, p.rect.y]);
    const m = page(8);
    expect(pos(m)).toEqual([
      [4, 4],
      [640, 4],
      [1276, 4],
      [4, 496],
      [640, 496],
      [1276, 496],
      [4, 4],
      [28, 28],
    ]);
    expect(m.panels.every((p) => p.rect.w === 632 && p.rect.h === 488)).toBe(true);
    expect(pos(page(8))).toEqual(pos(m));
  });

  it("the 13th open is refused and the shell reports the exact §4.4 message", () => {
    const m = page(12);
    expect(m.openPanel(spec("X"))).toBeUndefined();
    expect(m.panels).toHaveLength(MAX_PANELS_PER_PAGE);
    const h = makeShell();
    try {
      for (let i = 0; i < 12; i += 1) expect(h.shell.executeInput("MOST")).toBeUndefined();
      expect(h.shell.executeInput("MOST")).toBe("Page full (12 panels). Add a page or close a panel.");
    } finally {
      h.destroy();
    }
  });

  it("each undoable call adds exactly one undo entry", () => {
    const m = page(3);
    const [a, b] = m.panels;
    const one = (label: string, f: () => unknown): void => {
      const d = m.undoDepth;
      expect(f(), label).toBeTruthy();
      expect(m.undoDepth, label).toBe(d + 1);
    };
    one("commitRect", () => m.commitRect(a!.id, R(100, 100, 400, 300)));
    for (const z of DOCK_ZONES) one(`dock ${z}`, () => m.dockPanel(a!.id, z) || m.dockPanel(b!.id, z));
    one("tile 16:9", () => m.tile("16:9") || m.tile("32:9"));
    expect(overlapFreeCover(m)).toBe(true);
    one("tile 32:9", () => m.tile(m.preset.id === "32:9" ? "16:9" : "32:9"));
    expect(overlapFreeCover(m)).toBe(true);
    one("move", () => m.movePanel(a!.id, "down"));
    one("resize", () => m.resizePanel(a!.id, "left"));
    one("retargetSecurity", () => m.retargetSecurity(a!.id, { symbol: "MSFT", figi: "BBG000BPH459", figiOrigin: "mock" }));
    for (const g of ["A", "B", "C", "D"] as const) one(`setGroup ${g}`, () => m.setGroup(b!.id, g));
    one("cascade", () => m.cascade());
    one("replaceWith", () => m.replaceWith(m.toPersisted()));
  });

  it("view state, provenance and identity resolution add no undo entry", () => {
    const m = page(3);
    const id = m.panels[0]!.id;
    m.retargetSecurity(id, { symbol: "AAPL" });
    const d = m.undoDepth;
    m.focus(m.panels[1]!.id);
    m.cycleFocus(1);
    m.toggleMaximize(id);
    m.restoreMaximized();
    m.setLocked(true);
    m.setLocked(false);
    m.setSnap(false);
    m.setCanvas({ width: 1600, height: 900 });
    m.setFreshness(id, mockFreshness());
    m.setFunctionTab(id, "t2");
    expect(m.applyResolvedIdentity(id, "AAPL", { figi: "BBG000B9XRY4", symbolDisplay: "AAPL", exchange: "US", assetClass: "EQ", resolution: "deterministic_verified" })).toBe(true);
    expect(m.getPanel(id)).toMatchObject({ figi: "BBG000B9XRY4", figiOrigin: "verified", exchange: "US", assetClass: "EQ" });
    expect(m.undoDepth).toBe(d);
  });

  it("focus raises z to max + 1 and z is renumbered past 10,000", () => {
    const m = page(3);
    const [a] = m.panels;
    m.focus(a!.id);
    expect(a!.z).toBe(Math.max(...m.panels.map((p) => p.z)));
    expect(m.panelsByZ.at(-1)?.id).toBe(a!.id);
    for (let i = 0; i < 12_000; i += 1) m.cycleFocus(1);
    expect(Math.max(...m.panels.map((p) => p.z))).toBeLessThanOrEqual(10_001);
  });

  it("cycleFocus from no focus: +1 picks the first panel, -1 picks the last", () => {
    const m = page(3);
    const ids = m.panels.map((p) => p.id);
    // No public API clears focus while panels exist; force the latent state.
    const clear = (): void => {
      (m as unknown as { focusedId: string | undefined }).focusedId = undefined;
    };
    clear();
    expect(m.cycleFocus(-1)).toBe(ids[2]);
    clear();
    expect(m.cycleFocus(1)).toBe(ids[0]);
    // With focus present, wrapping is unchanged.
    m.focus(ids[0]!);
    expect(m.cycleFocus(-1)).toBe(ids[2]);
    expect(m.cycleFocus(1)).toBe(ids[0]);
  });

  it("locked pages refuse geometry changes and close but still open panels", () => {
    const m = page(2);
    const id = m.panels[0]!.id;
    m.setLocked(true);
    const d = m.undoDepth;
    expect(m.commitRect(id, R(300, 300, 400, 300))).toBe(false);
    expect(m.dockPanel(id, "left")).toBe(false);
    expect(m.movePanel(id, "right")).toBe(false);
    expect(m.resizePanel(id, "right")).toBe(false);
    expect(m.tile("32:9")).toBe(false);
    expect(m.cascade()).toBe(false);
    expect(m.closePanel(id)).toBe(false);
    expect(m.replaceWith(m.toPersisted())).toBe(false);
    expect(m.undoDepth).toBe(d);
    expect(m.openPanel(spec("NEW"))).toBeDefined();
  });

  it("locked pages refuse setGroup, setSymbol and retargetSecurity without an undo entry", () => {
    const m = page(2);
    const id = m.panels[0]!.id;
    const before = JSON.stringify(m.toPersisted());
    m.setLocked(true);
    const d = m.undoDepth;
    expect(m.setGroup(id, "B")).toBe(false);
    expect(m.setSymbol(id, "BBGSYNTHETIC1", "MSFT", "mock")).toBe(false);
    expect(m.retargetSecurity(id, { symbol: "PETR4", exchange: "BZ" })).toBe(false);
    expect(m.undoDepth).toBe(d);
    expect(JSON.stringify(m.toPersisted())).toBe(before.replace('"locked":false', '"locked":true'));
    m.setLocked(false);
    expect(m.setGroup(id, "B")).toBe(true);
    expect(m.setSymbol(id, "BBGSYNTHETIC1", "MSFT", "mock")).toBe(true);
    expect(m.getPanel(id)!.figiOrigin).toBe("mock");
    expect(m.retargetSecurity(id, { symbol: "PETR4", exchange: "BZ" })).toBe(true);
    expect(m.undoDepth).toBe(d + 3);
  });

  it("undo and redo are refused while locked: no geometry change", () => {
    const m = page(1);
    const id = m.panels[0]!.id;
    expect(m.commitRect(id, R(400, 400, 480, 320))).toBe(true);
    expect(m.undo()).toBe(true);
    expect(m.redo()).toBe(true);
    m.setLocked(true);
    expect(m.undo()).toBe(false);
    expect(m.getPanel(id)!.rect).toEqual(R(400, 400, 480, 320));
    m.setLocked(false);
    expect(m.undo()).toBe(true);
    m.setLocked(true);
    expect(m.redo()).toBe(false);
    expect(m.getPanel(id)!.rect).not.toEqual(R(400, 400, 480, 320));
    m.setLocked(false);
    expect(m.redo()).toBe(true);
    expect(m.getPanel(id)!.rect).toEqual(R(400, 400, 480, 320));
  });

  it("undo while locked never removes a panel opened on that page", () => {
    const m = new LayoutManager({ preset: "16:9", canvas: D });
    m.openPanel(spec("A"));
    m.openPanel(spec("B"));
    m.setLocked(true);
    expect(m.closePanel(m.panels[1]!.id)).toBe(false);
    const depth = m.undoDepth;
    expect(m.undo()).toBe(false);
    expect(m.panels.length).toBe(2);
    expect(m.undoDepth).toBe(depth);
    expect(m.redoDepth).toBe(0);
  });

  it("commitRect normalizes and rejects a non-finite rect without an undo entry", () => {
    const m = page(1);
    const id = m.panels[0]!.id;
    const d = m.undoDepth;
    expect(m.commitRect(id, R(Number.NaN, 0, 300, 200))).toBe(false);
    expect(m.commitRect(id, R(10.4, 20.6, 100, 50))).toBe(true);
    expect(m.getPanel(id)!.rect).toEqual(R(10, 21, 200, 120));
    expect(m.undoDepth).toBe(d + 1);
  });

  it("cascade() applies cascadeRects in ascending z order", () => {
    const m = page(4);
    m.focus(m.panels[0]!.id); // P0 becomes top-most
    const order = m.panelsByZ.map((p) => p.id);
    m.cascade();
    const rects = cascadeRects(4, D);
    order.forEach((id, i) => expect(m.getPanel(id)!.rect).toEqual(rects[i]));
  });

  it("setCanvas ignores sizes below MIN_CANVAS", () => {
    const m = new LayoutManager({ canvas: D });
    m.setCanvas({ width: 8, height: 8 });
    expect(m.canvasSize).toEqual(D);
    m.setCanvas({ width: 1024, height: 600 });
    expect(m.canvasSize).toEqual({ width: 1024, height: 600 });
  });

  it("undo / redo keep the D5 identity reconciliation", () => {
    const m = new LayoutManager({ canvas: D });
    const p = m.openPanel(spec("G", { symbol: "AAPL", figi: "BBG000B9XRY4" }))!;
    m.setFreshness(p.id, { ...mockFreshness(), code: "A" });
    m.movePanel(p.id, "right");
    m.undo(); // same identity: the live badge is kept
    expect(m.getPanel(p.id)!.freshness.code).toBe("A");
    m.setSymbol(p.id, "BBG000BPH459", "MSFT");
    m.setFreshness(p.id, { ...mockFreshness(), code: "A" });
    m.undo(); // identity changes back to AAPL: pending
    expect(m.getPanel(p.id)!.symbol).toBe("AAPL");
    expect(m.getPanel(p.id)!.freshness).toEqual(pendingFreshness());
    m.redo();
    expect(m.getPanel(p.id)!.symbol).toBe("MSFT");
    expect(m.getPanel(p.id)!.freshness).toEqual(pendingFreshness());
  });

  it("toPersisted / fromPersisted round-trip; restored panels start pending; mock FIGIs drop on a live hub", () => {
    const m = page(2);
    const id = m.panels[0]!.id;
    m.retargetSecurity(id, { symbol: "AAPL", figi: "BBGMOCK00001", figiOrigin: "mock", exchange: "US", assetClass: "EQ" });
    m.setGroup(id, "B");
    m.setFunctionTab(id, "fa");
    const pg = m.toPersisted();
    expect(JSON.stringify(pg)).not.toContain("freshness");
    const mock = LayoutManager.fromPersisted(pg, { live: false, canvas: D });
    expect(mock.toPersisted()).toEqual(pg);
    expect(mock.panels.every((p) => JSON.stringify(p.freshness) === JSON.stringify(pendingFreshness()))).toBe(true);
    const live = LayoutManager.fromPersisted(pg, { live: true, canvas: D });
    expect(live.getPanel(id)).toMatchObject({ symbol: "AAPL", group: "B", functionTab: "fa" });
    expect(live.getPanel(id)!.figi).toBeUndefined();
    expect(live.getPanel(id)!.figiOrigin).toBeUndefined();
  });

  it("fromPersisted repairs corrupt rects with placeRect over the accepted panels", () => {
    const pg = page(3).toPersisted();
    pg.panels[0]!.rect = { x: 1, y: 1, w: -1, h: -1 };
    pg.panels[2]!.rect = { x: "0", y: 0, w: 300, h: 200 } as unknown as typeof pg.panels[0]["rect"];
    const m = LayoutManager.fromPersisted(pg, { live: false, canvas: D });
    expect(m.repairedOnLoad).toBe(2);
    expect(m.panels[1]!.rect).toEqual(pg.panels[1]!.rect);
    expect(m.panels[0]!.rect).toEqual(placeRect([], D));
    expect(m.panels[2]!.rect).toEqual(placeRect([m.panels[0]!.rect, m.panels[1]!.rect], D));
  });

  it("keyboard move / resize of a panel past the canvas edge steps 8px and never shrinks or jumps", () => {
    const m = new LayoutManager({ preset: "16:9", canvas: D });
    const p = m.openPanel(spec("P0"))!;
    // Arranged in a larger window, then the host shrank back to D: the panel extends past it.
    expect(m.commitRect(p.id, R(1800, 4, 632, 488))).toBe(true);
    expect(m.resizePanel(p.id, "right")).toBe(false); // no 8px room inside the canvas: unchanged
    expect(m.getPanel(p.id)!.rect).toEqual(R(1800, 4, 632, 488));
    expect(m.movePanel(p.id, "left")).toBe(true);
    expect(m.getPanel(p.id)!.rect).toEqual(R(1792, 4, 632, 488));
    expect(m.movePanel(p.id, "right")).toBe(false); // never pushed further out
    expect(m.commitRect(p.id, R(4, 900, 632, 488))).toBe(true);
    expect(m.resizePanel(p.id, "down")).toBe(false);
    expect(m.getPanel(p.id)!.rect.h).toBe(488);
    expect(m.movePanel(p.id, "up")).toBe(true);
    expect(m.getPanel(p.id)!.rect).toEqual(R(4, 892, 632, 488));
    expect(m.movePanel(p.id, "left")).toBe(true); // the other axis is never pulled in
    expect(m.getPanel(p.id)!.rect).toEqual(R(0, 892, 632, 488));
    // Inside the canvas the 8px steps keep their old behavior.
    expect(m.commitRect(p.id, R(100, 100, 400, 300))).toBe(true);
    m.resizePanel(p.id, "right");
    m.movePanel(p.id, "right");
    expect(m.getPanel(p.id)!.rect).toEqual(R(108, 100, 408, 300));
  });
});
