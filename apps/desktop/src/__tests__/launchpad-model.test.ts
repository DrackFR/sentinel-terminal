// Shared exact geometry vectors of SPEC-0020 §7 (Amendment A1), imported by launchpad-model.test.ts.
import { describe, expect, it } from "vitest";
import {
  DEFAULT_CANVAS,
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
