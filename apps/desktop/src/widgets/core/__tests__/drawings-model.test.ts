import { describe, expect, it } from "vitest";
import { allocBars } from "../chart/core/types";
import {
  DRAWING_KINDS,
  createBarIndex,
  createDrawing,
  dragHandle,
  fibExtensionLevels,
  fibRetracementLevels,
  hitTest,
  magnetSnap,
  measure,
  moveDrawing,
  pointArity,
  projectDrawing,
  removeAll,
  removeAllStatement,
  removeDrawings,
  toEdge,
  type ProjectedDrawing,
} from "../chart/drawings/model";
import { parseDrawings, serializeDrawings } from "../chart/drawings/persist";
import { DRAWING_TOOLS, resolveToolShortcut } from "../chart/drawings/tools";
import type { Drawing, DrawingKind, DrawingStyle, Point } from "../chart/drawings/types";

const DAY = 86_400;
const d = (iso: string): number => Date.parse(`${iso}T00:00:00Z`) / 1000;
const STYLE: DrawingStyle = { color: "series-1", width: 1, dash: "solid" };

/** Weekday daily bars 2026-11-02 … 2026-11-13 (10 bars). */
function weekdayTimes(): Float64Array {
  const out: number[] = [];
  for (let t = d("2026-11-02"); t <= d("2026-11-13"); t += DAY) {
    const wd = new Date(t * 1000).getUTCDay();
    if (wd !== 0 && wd !== 6) out.push(t);
  }
  return Float64Array.from(out);
}

function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)] as number;
}

describe("bar-index space (§4.4.2)", () => {
  const T = weekdayTimes();
  const bi = createBarIndex(T, DAY);

  it("has 10 weekday bars and the step (T[n-1]-T[0])/(n-1)", () => {
    expect(T.length).toBe(10);
    expect(bi.step).toBe((11 * DAY) / 9);
  });

  it("Saturday 2026-11-07 → 13/3, Monday 2026-11-16 → 126/11 (1e-12)", () => {
    expect(Math.abs((bi.logicalOf(d("2026-11-07")) as number) - 13 / 3)).toBeLessThan(1e-12);
    expect(Math.abs((bi.logicalOf(d("2026-11-16")) as number) - 126 / 11)).toBeLessThan(1e-12);
  });

  it("round trips timeOf(logicalOf(t)) within 1e-6 s", () => {
    for (const t of [d("2026-11-07"), d("2026-11-16")]) {
      expect(Math.abs((bi.timeOf(bi.logicalOf(t) as number) as number) - t)).toBeLessThan(1e-6);
    }
    // before the first bar too
    const early = d("2026-10-20");
    expect(Math.abs((bi.timeOf(bi.logicalOf(early) as number) as number) - early)).toBeLessThan(1e-6);
  });

  it("weekly bars [2026-11-02, 2026-11-09]: Friday 2026-11-13 → 11/7", () => {
    const w = createBarIndex(Float64Array.from([d("2026-11-02"), d("2026-11-09")]), 604_800);
    expect(Math.abs((w.logicalOf(d("2026-11-13")) as number) - 11 / 7)).toBeLessThan(1e-12);
  });

  it("n = 0 → null; one bar uses the nominal step", () => {
    const empty = createBarIndex(new Float64Array(0), DAY);
    expect(empty.logicalOf(0)).toBeNull();
    expect(empty.timeOf(0)).toBeNull();
    const one = createBarIndex(Float64Array.from([d("2026-11-02")]), DAY);
    expect(one.step).toBe(DAY);
    expect(one.logicalOf(d("2026-11-04"))).toBe(2);
    expect(one.timeOf(-1)).toBe(d("2026-11-01"));
  });

  it("piecewise timeOf on the interior and beyond the last bar", () => {
    expect(bi.timeOf(4.5)).toBe(d("2026-11-06") + 1.5 * DAY);
    expect(bi.timeOf(9)).toBe(d("2026-11-13"));
    expect(bi.timeOf(10)).toBe(d("2026-11-13") + bi.step);
  });
});

describe("edits (§4.4.2)", () => {
  const T = weekdayTimes();
  const bi = createBarIndex(T, DAY);

  it("whole-shape move +1 bar: Thu 11-05 → Fri 11-06 becomes Fri 11-06 → Mon 11-09", () => {
    const tl = createDrawing({
      id: "a",
      kind: "trend",
      points: [
        { t: d("2026-11-05"), p: 10 },
        { t: d("2026-11-06"), p: 11 },
      ],
      style: STYLE,
    });
    const moved = moveDrawing(tl, { dl: 1, dp: 0.5 }, bi);
    expect(moved.points[0]?.t).toBe(d("2026-11-06"));
    expect(moved.points[1]?.t).toBe(d("2026-11-09"));
    expect(new Date((moved.points[1]?.t as number) * 1000).getUTCDay()).toBe(1);
    expect(moved.points.map((p) => p.p)).toEqual([10.5, 11.5]);
  });

  it("horizontal line and horizontal ray move only in price (t kept)", () => {
    for (const kind of ["hline", "hray"] as const) {
      const h = createDrawing({ id: kind, kind, points: [{ t: d("2026-11-05"), p: 50 }], style: STYLE });
      const m = moveDrawing(h, { dl: 2.7, dp: -3 }, bi);
      expect(m.points[0]).toEqual({ t: d("2026-11-05"), p: 47 });
      // hline handle: price only; hray handle: its start point (t and p)
      const dragged = dragHandle(h, 0, { t: d("2026-11-12"), p: 60 }, bi);
      expect(dragged.points[0]).toEqual({ t: kind === "hline" ? d("2026-11-05") : d("2026-11-12"), p: 60 });
    }
  });

  it("vertical line moves only in time and snaps to the nearest bar time", () => {
    const v = createDrawing({ id: "v", kind: "vline", points: [{ t: d("2026-11-05"), p: 50 }], style: STYLE });
    const m = moveDrawing(v, { dl: 1.4, dp: 99 }, bi);
    expect(m.points[0]).toEqual({ t: d("2026-11-06"), p: 50 });
    const m2 = moveDrawing(v, { dl: 1.6, dp: 0 }, bi);
    expect(m2.points[0]?.t).toBe(d("2026-11-09"));
    const h = dragHandle(v, 0, { t: d("2026-11-07") + 3600, p: 1 }, bi);
    expect(h.points[0]).toEqual({ t: d("2026-11-06"), p: 50 });
  });

  it("handles 0/1 move one point; rectangle handles 2/3 give the stated corners", () => {
    const a: Point = { t: 100, p: 10 };
    const b: Point = { t: 200, p: 20 };
    const r = createDrawing({ id: "r", kind: "rect", points: [a, b], style: STYLE });
    const to: Point = { t: 300, p: 30 };
    expect(dragHandle(r, 0, to).points).toEqual([to, b]);
    expect(dragHandle(r, 1, to).points).toEqual([a, to]);
    // handle 2 → [(t_d, p_a), (t_b, p_d)]
    expect(dragHandle(r, 2, to).points).toEqual([
      { t: 300, p: 10 },
      { t: 200, p: 30 },
    ]);
    // handle 3 → [(t_a, p_d), (t_d, p_b)]
    expect(dragHandle(r, 3, to).points).toEqual([
      { t: 100, p: 30 },
      { t: 300, p: 20 },
    ]);
    expect(dragHandle(r, 4, to)).toBe(r);
  });

  it("locked drawings ignore move, drag and delete; Remove all reports the locked count", () => {
    const base = { kind: "trend" as const, style: STYLE, points: [{ t: d("2026-11-05"), p: 1 }, { t: d("2026-11-06"), p: 2 }] };
    const locked = createDrawing({ ...base, id: "L1", locked: true });
    const locked2 = createDrawing({ ...base, id: "L2", locked: true });
    const free = createDrawing({ ...base, id: "F" });
    expect(moveDrawing(locked, { dl: 1, dp: 1 }, bi)).toBe(locked);
    expect(dragHandle(locked, 0, { t: 0, p: 0 }, bi)).toBe(locked);
    const del = removeDrawings([locked, free], ["L1"]);
    expect(del.items.map((x) => x.id)).toEqual(["L1", "F"]);
    expect(del.removed).toBe(0);
    expect(del.lockedKept).toBe(1);
    const all = removeAll([locked, free, locked2]);
    expect(all.items.map((x) => x.id)).toEqual(["L1", "L2"]);
    expect(all.lockedKept).toBe(2);
    expect(all.removed).toBe(1);
    expect(removeAllStatement(all.lockedKept)).toBe("2 locked drawings were kept.");
    expect(removeAllStatement(0)).toBeNull();
  });
});

describe("magnet (§4.4.2)", () => {
  const T = weekdayTimes();
  const bi = createBarIndex(T, DAY);
  const bars = allocBars(10);
  bars.time.set(T);
  // bar 5 (Mon 11-09): O 100, H 120, L 90, C 110
  bars.open[5] = 100;
  bars.high[5] = 120;
  bars.low[5] = 90;
  bars.close[5] = 110;
  const priceToY = (p: number): number => 1000 - p; // 1 px per price unit
  const cursorT = d("2026-11-09") + 0.3 * DAY; // logical 5 + 0.3/3 … rounds to 5

  it("weak snaps at 8 px and not at 9 px; snapped t is exactly T[i]", () => {
    const at8 = magnetSnap({ t: cursorT, p: 128 }, bi, bars, "weak", priceToY, "ohlc");
    expect(at8.snapped).toBe(true);
    expect(at8.point).toEqual({ t: T[5], p: 120 });
    expect(at8.point.t).toBe(d("2026-11-09"));
    const at9 = magnetSnap({ t: cursorT, p: 129 }, bi, bars, "weak", priceToY, "ohlc");
    expect(at9.snapped).toBe(false);
    expect(at9.point).toEqual({ t: cursorT, p: 129 });
  });

  it("strong always snaps; off keeps the raw point", () => {
    const s = magnetSnap({ t: cursorT, p: 500 }, bi, bars, "strong", priceToY, "ohlc");
    expect(s.snapped).toBe(true);
    expect(s.point).toEqual({ t: d("2026-11-09"), p: 120 });
    const o = magnetSnap({ t: cursorT, p: 120 }, bi, bars, "off", priceToY, "ohlc");
    expect(o.snapped).toBe(false);
    expect(o.point).toEqual({ t: cursorT, p: 120 });
  });

  it("skips NaN candidates; line series uses the value only; an all-NaN bar never snaps", () => {
    const b2 = allocBars(10);
    b2.time.set(T);
    b2.close[5] = 110;
    b2.high[5] = Number.NaN;
    const s = magnetSnap({ t: cursorT, p: 119 }, bi, b2, "strong", priceToY, "ohlc");
    expect(s.point.p).toBe(110);
    const line = magnetSnap({ t: cursorT, p: 91 }, bi, bars, "strong", priceToY, "line");
    expect(line.point.p).toBe(110);
    const none = magnetSnap({ t: d("2026-11-02"), p: 0 }, bi, b2, "strong", priceToY, "ohlc");
    expect(none.snapped).toBe(false);
    expect(none.point).toEqual({ t: d("2026-11-02"), p: 0 });
  });
});

describe("Fibonacci (§4.4.2)", () => {
  it("retracement p0 = 100, p1 = 200 → 200, 176.4, 161.8, 150, 138.2, 121.4, 100", () => {
    const lv = fibRetracementLevels({ t: 0, p: 100 }, { t: 1, p: 200 });
    const expected = [200, 176.4, 161.8, 150, 138.2, 121.4, 100];
    expect(lv).toHaveLength(7);
    lv.forEach((l, i) => expect(Math.abs(l.price - (expected[i] as number))).toBeLessThan(1e-9));
    expect(lv.map((l) => l.label)).toEqual(["0.0%", "23.6%", "38.2%", "50.0%", "61.8%", "78.6%", "100.0%"]);
  });

  it("extension price(L) = p2 + (p1 − p0)·L for L ∈ [0, 0.618, 1, 1.618, 2.618]", () => {
    const p0 = { t: 0, p: 100 };
    const p1 = { t: 1, p: 150 };
    const p2 = { t: 2, p: 120 };
    const lv = fibExtensionLevels(p0, p1, p2);
    expect(lv.map((l) => l.level)).toEqual([0, 0.618, 1, 1.618, 2.618]);
    for (const l of lv) expect(l.price).toBe(120 + 50 * l.level);
    expect(lv.map((l) => l.label)).toEqual(["0.0%", "61.8%", "100.0%", "161.8%", "261.8%"]);
  });

  it("retracement lines run from min(x0, x1) to the plot's right edge", () => {
    const f = createDrawing({ id: "f", kind: "fib-retracement", points: [{ t: 50, p: 100 }, { t: 10, p: 200 }], style: STYLE });
    const pd = projectDrawing(f, (t) => t, (p) => 300 - p, { w: 400, h: 300 }) as ProjectedDrawing;
    expect(pd.levels).toHaveLength(7);
    for (const l of pd.levels) {
      expect(l.x0).toBe(10);
      expect(l.x1).toBe(400);
    }
  });
});

describe("measure (§4.4.2)", () => {
  it("(t 0, 100) → (t 63,115,200, 121) gives Δ 21, 21.00 %, 730.5 d", () => {
    const bi = createBarIndex(Float64Array.from([0, DAY]), DAY);
    const m = measure({ t: 0, p: 100 }, { t: 63_115_200, p: 121 }, bi, "D");
    expect(m.dPrice).toBe(21);
    expect((m.dPct as number).toFixed(2)).toBe("21.00");
    expect(m.pctText).toBe("21.00 %");
    expect(m.dTime).toBe(63_115_200);
    expect(m.timeText).toBe("730.5 d");
    expect(m.bars).toBe(Math.round(63_115_200 / DAY));
  });

  it("p0 = 0 → dPct null shown as —; intraday shows h:mm; bars = round(Δlogical)", () => {
    const m = measure({ t: 0, p: 0 }, { t: 5400, p: 3 }, null, "I");
    expect(m.dPct).toBeNull();
    expect(m.pctText).toBe("—");
    expect(m.timeText).toBe("1:30");
    expect(m.bars).toBeNull();
    const T = weekdayTimes();
    const bi = createBarIndex(T, DAY);
    expect(measure({ t: d("2026-11-05"), p: 1 }, { t: d("2026-11-09"), p: 2 }, bi, "D").bars).toBe(2);
  });
});

describe("toEdge (§4.4.2)", () => {
  it("from (10, 10) in 100 × 50: (1, 0) → 90 and (0, −2) → 5", () => {
    expect(toEdge(10, 10, 1, 0, 100, 50)).toBe(90);
    expect(toEdge(10, 10, 0, -2, 100, 50)).toBe(5);
  });
  it("zero direction → 0; outside the box → 0", () => {
    expect(toEdge(10, 10, 0, 0, 100, 50)).toBe(0);
    expect(toEdge(150, 10, 1, 0, 100, 50)).toBe(0);
  });
});

describe("hit-testing (§4.4.2)", () => {
  const plot = { w: 1000, h: 500 };
  const toX = (t: number): number => t;
  const toY = (p: number): number => p;
  const mk = (id: string, kind: DrawingKind, pts: [number, number][], extra: Partial<Drawing> = {}): Drawing =>
    createDrawing({ id, kind, points: pts.map(([t, p]) => ({ t, p })), style: STYLE, ...extra });
  const project = (ds: readonly Drawing[]): (ProjectedDrawing | null)[] => ds.map((x) => projectDrawing(x, toX, toY, plot));

  it("line body within 6 px hits, 7 px misses", () => {
    const ds = [mk("t", "trend", [[100, 100], [300, 100]])];
    const pr = project(ds);
    expect(hitTest(ds, pr, 200, 106)).toEqual({ id: "t", index: 0, part: "body", handle: null });
    expect(hitTest(ds, pr, 200, 107)).toBeNull();
    expect(hitTest(ds, pr, 306, 100)?.part).toBe("body");
    expect(hitTest(ds, pr, 307, 100)).toBeNull();
  });

  it("handles have a 5 px radius and take precedence over bodies (even of a drawing on top)", () => {
    const below = mk("below", "trend", [[100, 100], [300, 100]]);
    const above = mk("above", "trend", [[100, 105], [300, 105]]);
    const ds = [below, above];
    const pr = project(ds);
    // (103, 100): 3 px from below's handle 0; 5 px from above's body, 5.83 px from above's handle
    expect(hitTest(ds, pr, 103, 100)).toEqual({ id: "below", index: 0, part: "handle", handle: 0 });
    // handle radius: 5 px hits, 5.5 px does not (body of below still hits at that point)
    const single = [mk("s", "trend", [[100, 100], [300, 300]])];
    const ps = project(single);
    expect(hitTest(single, ps, 104, 97)).toEqual({ id: "s", index: 0, part: "handle", handle: 0 }); // 5 px
    expect(hitTest(single, ps, 104, 96)).toEqual({ id: "s", index: 0, part: "body", handle: null }); // 5.66 px
  });

  it("topmost (last) drawing wins among bodies", () => {
    const ds = [mk("a", "trend", [[0, 200], [500, 200]]), mk("b", "trend", [[0, 202], [500, 202]])];
    expect(hitTest(ds, project(ds), 250, 201)?.id).toBe("b");
  });

  it("rays and extended lines use the clipped segment", () => {
    const ray = [mk("r", "ray", [[100, 100], [200, 100]])];
    expect(hitTest(ray, project(ray), 900, 100)?.id).toBe("r");
    expect(hitTest(ray, project(ray), 50, 100)).toBeNull();
    const ext = [mk("e", "extended", [[100, 100], [200, 100]])];
    expect(hitTest(ext, project(ext), 20, 100)?.id).toBe("e");
    expect(hitTest(ext, project(ext), 990, 100)?.id).toBe("e");
  });

  it("rectangles and ellipses hit inside or within 6 px of the outline", () => {
    const r = [mk("r", "rect", [[100, 100], [200, 200]])];
    const pr = project(r);
    expect(hitTest(r, pr, 150, 150)?.part).toBe("body");
    expect(hitTest(r, pr, 206, 150)?.part).toBe("body");
    expect(hitTest(r, pr, 207, 150)).toBeNull();
    const e = [mk("e", "ellipse", [[100, 100], [200, 200]])];
    const pe = project(e);
    expect(hitTest(e, pe, 150, 150)?.part).toBe("body");
    expect(hitTest(e, pe, 206, 150)?.part).toBe("body");
    expect(hitTest(e, pe, 207, 150)).toBeNull();
  });

  it("text hits within its bounding box (caller-supplied size)", () => {
    const t = [mk("x", "text", [[100, 100]], { text: "hello" })];
    const pr = t.map((x) => projectDrawing(x, toX, toY, plot, () => ({ w: 50, h: 20 })));
    expect(hitTest(t, pr, 140, 108)?.id).toBe("x");
    expect(hitTest(t, pr, 151, 100)).toBeNull();
    expect(hitTest(t, pr, 120, 111)).toBeNull();
  });

  it("hidden drawings are skipped; locked drawings are still selectable", () => {
    const ds = [mk("h", "trend", [[0, 0], [100, 0]], { hidden: true }), mk("l", "trend", [[0, 50], [100, 50]], { locked: true })];
    const pr = project(ds);
    expect(hitTest(ds, pr, 50, 0)).toBeNull();
    expect(hitTest(ds, pr, 50, 50)?.id).toBe("l");
  });

  it("perf: hit-test over 200 drawings < 1 ms (median after warm-up)", { retry: 1 }, () => {
    const kinds: DrawingKind[] = ["trend", "ray", "extended", "rect", "ellipse", "channel", "triangle", "path", "text", "fib-retracement"];
    const ds: Drawing[] = [];
    for (let i = 0; i < 200; i++) {
      const kind = kinds[i % kinds.length] as DrawingKind;
      const n = pointArity(kind).min;
      const pts: [number, number][] = [];
      for (let k = 0; k < n; k++) pts.push([(i * 37 + k * 23) % 900, ((i * 13 + k * 41) % 400) + 20]);
      ds.push(mk(`d${i}`, kind, pts, kind === "text" ? { text: "note" } : {}));
    }
    const pr = project(ds);
    // a point that misses everything forces a scan of all 200 drawings
    const px = 999;
    const py = 2;
    for (let i = 0; i < 50; i++) hitTest(ds, pr, px, py);
    const runs: number[] = [];
    for (let r = 0; r < 31; r++) {
      const t0 = performance.now();
      hitTest(ds, pr, px, py);
      runs.push(performance.now() - t0);
    }
    const projRuns: number[] = [];
    for (let r = 0; r < 31; r++) {
      const t0 = performance.now();
      hitTest(ds, project(ds), px, py);
      projRuns.push(performance.now() - t0);
    }
    const med = median(runs);
    process.stdout.write(`[perf] drawings hit-test 200: median ${med.toFixed(4)} ms; with projection ${median(projRuns).toFixed(4)} ms\n`);
    expect(med).toBeLessThan(1);
  });
});

describe("point arity and round trip for every kind (§7 G drawings)", () => {
  const T = weekdayTimes();

  it("defines point counts", () => {
    for (const k of ["trend", "ray", "extended", "rect", "ellipse", "measure", "fib-retracement"] as const) {
      expect(pointArity(k)).toEqual({ min: 2, max: 2 });
    }
    for (const k of ["hline", "hray", "vline", "text", "price-note"] as const) expect(pointArity(k)).toEqual({ min: 1, max: 1 });
    for (const k of ["channel", "fib-extension", "triangle"] as const) expect(pointArity(k)).toEqual({ min: 3, max: 3 });
    expect(pointArity("path").min).toBe(2);
    expect(pointArity("path").max).toBe(Number.POSITIVE_INFINITY);
    expect(() => createDrawing({ id: "x", kind: "trend", points: [{ t: 0, p: 0 }], style: STYLE })).toThrow(RangeError);
  });

  it("create → serialize → reload is identical for every drawing kind", () => {
    expect(DRAWING_KINDS).toHaveLength(16);
    const items: Drawing[] = DRAWING_KINDS.map((kind, i) => {
      const n = kind === "path" ? 5 : pointArity(kind).min;
      const points: Point[] = [];
      for (let k = 0; k < n; k++) points.push({ t: (T[(i + k) % 10] as number) + 0.5, p: 100.125 + k * 3.3 - i });
      return createDrawing({
        id: `id-${kind}`,
        kind,
        points,
        style: { color: `series-${(i % 8) + 1}`, width: ((i % 3) + 1) as 1 | 2 | 3, dash: (["solid", "dash", "dot"] as const)[i % 3] as "solid" },
        ...(kind === "text" || kind === "price-note" ? { text: `note ${i} é` } : {}),
        locked: i % 4 === 0,
        hidden: i % 5 === 0,
      });
    });
    const doc = { v: 1 as const, figi: "FIGTEST00001", scope: "D" as const, mode: "SplitAdjusted" as const, items };
    const ser = serializeDrawings(doc);
    expect(ser.statement).toBeNull();
    const back = parseDrawings(ser.json, { figi: doc.figi, scope: "D", mode: "SplitAdjusted" });
    expect(back.dropped).toBe(0);
    expect(back.doc).toEqual(doc);
    for (const it of items) {
      const p = projectDrawing(it, (t) => t / 1e6, (p) => p, { w: 1e6, h: 1e6 });
      expect(p).not.toBeNull();
    }
  });
});

describe("toolbar tool table (§4.4)", () => {
  it("exposes the 12 tools in order with their shortcuts", () => {
    expect(DRAWING_TOOLS.map((t) => t.label)).toEqual([
      "Cursor",
      "Trend line",
      "Channel",
      "Fibonacci",
      "Shapes",
      "Text",
      "Measure",
      "Zoom",
      "Magnet",
      "Lock",
      "Hide",
      "Remove",
    ]);
    expect(DRAWING_TOOLS.map((t) => t.shortcut)).toEqual([
      "Alt+V",
      "Alt+T",
      "Alt+P",
      "Alt+F",
      "Alt+R",
      "Alt+X",
      "Alt+M",
      "Alt+Z",
      "Alt+G",
      "Alt+L",
      "Alt+D",
      "Delete",
    ]);
    expect(DRAWING_TOOLS.map((t) => t.order)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    expect(DRAWING_TOOLS[1]?.subTools.map((s) => s.label)).toEqual([
      "Trend line",
      "Ray",
      "Extended line",
      "Horizontal line",
      "Horizontal ray",
      "Vertical line",
    ]);
    expect(DRAWING_TOOLS[4]?.subTools.map((s) => s.label)).toEqual(["Rectangle", "Ellipse", "Triangle", "Path"]);
    expect(DRAWING_TOOLS[8]?.subTools.map((s) => s.label)).toEqual(["Off", "Weak", "Strong"]);
  });

  it("every drawing kind is reachable from a sub-tool", () => {
    const kinds = new Set<string>();
    for (const t of DRAWING_TOOLS) for (const s of t.subTools) if ("kind" in s) kinds.add(s.kind);
    expect([...kinds].sort()).toEqual([...DRAWING_KINDS].sort());
  });

  it("resolves shortcuts (Alt+H → horizontal line, Delete → remove selected)", () => {
    const k = (key: string, code: string, altKey = true) => ({ altKey, key, code });
    expect(resolveToolShortcut(k("v", "KeyV"))).toEqual({ toolId: "cursor", subToolId: "cursor-cross" });
    expect(resolveToolShortcut(k("h", "KeyH"))).toEqual({ toolId: "trend", subToolId: "hline" });
    expect(resolveToolShortcut(k("t", "KeyT"))).toEqual({ toolId: "trend", subToolId: "trend" });
    expect(resolveToolShortcut(k("g", "KeyG"))).toEqual({ toolId: "magnet", subToolId: null });
    expect(resolveToolShortcut(k("†", "KeyT"))?.subToolId).toBe("trend");
    expect(resolveToolShortcut(k("Delete", "Delete", false))).toEqual({ toolId: "remove", subToolId: "remove-selected" });
    expect(resolveToolShortcut(k("v", "KeyV", false))).toBeNull();
    expect(resolveToolShortcut(k("q", "KeyQ"))).toBeNull();
    expect(resolveToolShortcut({ altKey: true, key: "s", code: "KeyS" })).toBeNull();
    expect(resolveToolShortcut({ altKey: true, ctrlKey: true, key: "v", code: "KeyV" })).toBeNull();
  });
});

