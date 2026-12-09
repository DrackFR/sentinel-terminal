// @vitest-environment jsdom
// SPEC-0016 §7 M1: the Canvas renderers (Bar, Line, Radar, Choropleth) render fixture Arrow data,
// pause on setVisible(false), repaint on setVisible(true), leak nothing across 20 render/dispose
// cycles and fire selection callbacks with the right keys; first-paint budget proxies (§5).
// jsdom has no 2D context: a recording fake stands in, plus ResizeObserver / rAF / layout stubs.
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import type { OutputRenderer, OutputRendererHandle } from "../apps/contracts";
import { BAR_RENDERER } from "../apps/renderers/bar";
import { dateTicks, fmtValue, liveCanvasCharts, niceTicks, parseColor, spread } from "../apps/renderers/canvas";
import { CHOROPLETH_RENDERER, countryAt } from "../apps/renderers/choropleth";
import { PACK_RENDERERS } from "../apps/renderers/index";
import { LINE_RENDERER } from "../apps/renderers/line";
import { KPI_RENDERER, sparkValues } from "../apps/renderers/kpi";
import { RADAR_RENDERER } from "../apps/renderers/radar";
import { joinSync, syncMembers } from "../apps/renderers/sync";
import { visibleTooltip } from "../../../ui/Tooltip";
import { OUTLINE_BOUNDS, decodeOutline, worldOutline } from "../shared/world/outline";
import { OUTLINE_DATA } from "../shared/world/outline-data";
import { buildArrow, date, f64, utf8 } from "../demo/arrow";

// ---- environment stubs ----

let paintCalls = 0;
/** Every string painted with fillText since the last reset (value labels, tags, axis titles). */
let texts: string[] = [];
function fakeContext(): CanvasRenderingContext2D {
  const target: Record<string, unknown> = {
    measureText: (t: string) => ({ width: t.length * 6 }),
    createLinearGradient: () => ({ addColorStop: () => undefined }),
    fillText: (t: unknown) => {
      paintCalls += 1;
      texts.push(String(t));
    },
  };
  return new Proxy(target, {
    get(t, prop: string) {
      if (prop in t) return t[prop];
      return (..._args: unknown[]) => {
        paintCalls += 1;
      };
    },
    set(t, prop: string, v) {
      t[prop] = v;
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}

const W = 720;
const H = 280;
let liveObservers = 0;
let observed = 0;
const observers: FakeRO[] = [];
class FakeRO {
  private targets = new Set<Element>();
  constructor(private readonly cb: ResizeObserverCallback) {
    liveObservers += 1;
    observers.push(this);
  }
  observe(t: Element): void {
    if (!this.targets.has(t)) observed += 1;
    this.targets.add(t);
  }
  unobserve(t: Element): void {
    if (this.targets.delete(t)) observed -= 1;
  }
  disconnect(): void {
    observed -= this.targets.size;
    this.targets.clear();
    liveObservers -= 1;
  }
  fire(): void {
    if (this.targets.size > 0) this.cb([], this as unknown as ResizeObserver);
  }
}

const restore: (() => void)[] = [];
let frameId = 0;
const frames = new Map<number, FrameRequestCallback>();
const origAdd = EventTarget.prototype.addEventListener;
const origRem = EventTarget.prototype.removeEventListener;
// Installed at module level so the first-paint measurements (taken at collection) see them too.
{
  const proto = HTMLCanvasElement.prototype as unknown as { getContext: unknown };
  const orig = proto.getContext;
  proto.getContext = function getContext() {
    return fakeContext();
  };
  restore.push(() => (proto.getContext = orig));
  for (const [prop, v] of [
    ["clientWidth", W],
    ["clientHeight", H],
  ] as const) {
    const desc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, prop);
    Object.defineProperty(HTMLElement.prototype, prop, { configurable: true, get: () => v });
    restore.push(() => {
      if (desc !== undefined) Object.defineProperty(HTMLElement.prototype, prop, desc);
    });
  }
  const g = globalThis as unknown as Record<string, unknown>;
  const ro = g["ResizeObserver"];
  g["ResizeObserver"] = FakeRO;
  restore.push(() => (g["ResizeObserver"] = ro));
  // rAF runs synchronously on demand (flushFrames) so tests can count paints deterministically.
  const raf = g["requestAnimationFrame"];
  const caf = g["cancelAnimationFrame"];
  g["requestAnimationFrame"] = (cb: FrameRequestCallback) => {
    frames.set(++frameId, cb);
    return frameId;
  };
  g["cancelAnimationFrame"] = (id: number) => frames.delete(id);
  restore.push(() => {
    g["requestAnimationFrame"] = raf;
    g["cancelAnimationFrame"] = caf;
  });
}
afterAll(() => {
  for (const r of restore.splice(0).reverse()) r();
});
afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

function flushFrames(): void {
  const list = [...frames.values()];
  frames.clear();
  for (const cb of list) cb(0);
}

// ---- fixtures ----

const meta = { asOf: "2026-12-07T21:00:00Z", queryHash: "test" };
const barArrow = (): ArrayBuffer =>
  buildArrow(
    { category: utf8(["Sector A", "Sector B", "Sector C", "Sector D"]), total: f64([0.12, -0.05, 0.3, 0.02]), max: f64([0.4, 0.1, 0.5, 0.2]) },
    { ...meta, render: { mode: "grouped", format: "pct", series: [{ column: "total", label: "Total" }, { column: "max", label: "Max" }], guides: [{ value: 0.08, label: "Benchmark" }] } },
  );
const lineArrow = (): ArrayBuffer => {
  const x = Array.from({ length: 161 }, (_, i) => -0.5 + i / 100);
  return buildArrow(
    { x: f64(x), a: f64(x.map((v) => Math.exp(-((v - 0.1) ** 2) / 0.02))), b: f64(x.map((v) => Math.exp(-((v + 0.1) ** 2) / 0.01))), c: f64(x.map((v) => Math.exp(-((v - 0.3) ** 2) / 0.03))) },
    { ...meta, render: { xFormat: "pct", series: [{ column: "a", label: "Total", fill: true }, { column: "b", label: "Min" }, { column: "c", label: "Max", dashed: true }] } },
  );
};
const radarArrow = (): ArrayBuffer =>
  buildArrow({ axis: utf8(["Value", "Quality", "Momentum", "Growth", "Size"]), security: f64([80, 55, 62, 40, 70]), peers: f64([50, 50, 48, 52, 55]) }, { ...meta, render: { min: 0, max: 100 } });
const choroArrow = (): ArrayBuffer =>
  buildArrow({ iso3: utf8(["BRA", "USA", "DEU", "IND", "ZAF"]), value: f64([4.6, 2.9, 2.3, 3.6, 4.5]), label: utf8(["Brazil", "United States", "Germany", "India", "South Africa"]) }, { ...meta, render: { scale: "sequential", unit: "%" } });

const CASES: readonly [string, OutputRenderer, () => ArrayBuffer][] = [
  ["Bar", BAR_RENDERER, barArrow],
  ["Line", LINE_RENDERER, lineArrow],
  ["Radar", RADAR_RENDERER, radarArrow],
  ["Choropleth", CHOROPLETH_RENDERER, choroArrow],
];

function mount(r: OutputRenderer, arrow: ArrayBuffer, onSelect?: (s: { key: string }) => void): { box: HTMLElement; h: OutputRendererHandle } {
  const box = document.createElement("div");
  document.body.append(box);
  return { box, h: r.render(box, arrow, {}, onSelect) };
}

// ---- tests ----

describe("first-paint budgets (SPEC-0016 §5)", () => {
  const BUDGET: Readonly<Record<string, number>> = { Bar: 30, Line: 30, Radar: 30, Choropleth: 60 };
  // One warm-up render of an unrelated Bar fixture loads the shared Arrow decode / formatting code
  // (module JIT, Intl formatters); the world outline is NOT warmed, so Choropleth includes its
  // first decode as §5 requires.
  const warm = BAR_RENDERER.render(document.createElement("div"), radarArrow(), {});
  warm.dispose();
  for (const [name, renderer, fixture] of CASES) {
    // Each sample is a full first paint of a fresh renderer instance. Choropleth: the first mount
    // only (it includes the one-time outline decode); others: best of 3 (scheduler noise).
    const samples: number[] = [];
    for (let i = 0; i < (renderer === CHOROPLETH_RENDERER ? 1 : 3); i += 1) {
      const arrow = fixture();
      const box = document.createElement("div");
      const t0 = performance.now();
      const h = renderer.render(box, arrow, {});
      samples.push(performance.now() - t0);
      h.dispose();
    }
    const ms = Math.min(...samples);
    it(`${name} first paint ${ms.toFixed(2)} ms < ${BUDGET[name] ?? 30} ms`, () => {
      expect(ms).toBeLessThan(BUDGET[name] ?? 30);
    });
  }
});

describe("world outline", () => {
  it("decodes ISO3-keyed rings within bounds, cached, ≤ 300 KB of source", () => {
    const shapes = worldOutline();
    expect(worldOutline()).toBe(shapes);
    expect(shapes.length).toBeGreaterThan(170);
    const iso = new Set(shapes.map((s) => s.iso3));
    for (const c of ["USA", "BRA", "DEU", "IND", "CHN", "ZAF", "AUS", "FRA"]) expect(iso.has(c)).toBe(true);
    for (const s of shapes) {
      expect(s.iso3).toMatch(/^[A-Z]{3}$/);
      for (const r of s.rings) {
        expect(r.length % 2).toBe(0);
        // Antimeridian rings are continuous; each ring (or its ±360° copy) overlaps the frame.
        let onFrame = false;
        for (let i = 0; i < r.length; i += 2) if (Math.abs(r[i] ?? 0) <= 180) onFrame = true;
        expect(onFrame).toBe(true);
        for (let i = 0; i < r.length; i += 2) {
          expect(Math.abs(r[i] ?? 0)).toBeLessThan(360);
          expect(r[i + 1] ?? 0).toBeGreaterThanOrEqual(OUTLINE_BOUNDS.minLat - 1);
          expect(r[i + 1] ?? 0).toBeLessThanOrEqual(OUTLINE_BOUNDS.maxLat + 1);
        }
      }
    }
    expect(OUTLINE_DATA.length).toBeLessThan(300_000);
    expect(decodeOutline(OUTLINE_DATA).length).toBe(shapes.length);
    expect(countryAt(-50, -10)).toBe("BRA");
    expect(countryAt(10, 51)).toBe("DEU");
    expect(countryAt(-30, 0)).toBeUndefined();
  });
});

describe("canvas helpers", () => {
  it("parses token colours and builds nice ticks", () => {
    expect(parseColor("#78aaff")).toEqual([120, 170, 255, 1]);
    expect(parseColor(["rgba", "(237, 237, 238, 0.07)"].join(""))).toEqual([237, 237, 238, 0.07]);
    expect(niceTicks(-0.05, 0.5, 5)).toEqual([-0.1, 0, 0.1, 0.2, 0.3, 0.4, 0.5]);
  });

  it("PACK_RENDERERS registers every kind owned by this Spec", () => {
    expect(PACK_RENDERERS.map((r) => r.kind).sort()).toEqual(["Bar", "Choropleth", "Kpi", "Line", "Radar", "Table", "Text", "TimeSeries"]);
  });
});

describe.each(CASES)("%s renderer", (_name, renderer, fixture) => {
  it("renders fixture Arrow data (paints, legend for ≥ 2 series)", () => {
    paintCalls = 0;
    const { box, h } = mount(renderer, fixture());
    expect(paintCalls).toBeGreaterThan(10);
    expect(box.querySelector("canvas")).not.toBeNull();
    if (renderer !== CHOROPLETH_RENDERER) expect(box.querySelectorAll(".sq-chart__legend-item").length).toBeGreaterThanOrEqual(2);
    h.dispose();
  });

  it("pauses on setVisible(false) and repaints on setVisible(true)", () => {
    const { h } = mount(renderer, fixture());
    flushFrames();
    h.setVisible(false);
    paintCalls = 0;
    for (const o of observers) o.fire();
    h.update(fixture());
    flushFrames();
    expect(paintCalls).toBe(0);
    expect(frames.size).toBe(0);
    h.setVisible(true);
    expect(paintCalls).toBeGreaterThan(10);
    paintCalls = 0;
    for (const o of observers) o.fire();
    flushFrames();
    expect(paintCalls).toBeGreaterThan(10);
    h.dispose();
  });

  it("leaks nothing across 20 render/dispose cycles", () => {
    const baseObs = liveObservers;
    let added = 0;
    let removed = 0;
    const add = vi.spyOn(EventTarget.prototype, "addEventListener").mockImplementation(function (this: EventTarget, ...a) {
      added += 1;
      origAdd.apply(this, a);
    });
    const rem = vi.spyOn(EventTarget.prototype, "removeEventListener").mockImplementation(function (this: EventTarget, ...a) {
      removed += 1;
      origRem.apply(this, a);
    });
    const box = document.createElement("div");
    document.body.append(box);
    for (let i = 0; i < 20; i += 1) {
      const h = renderer.render(box, fixture(), {}, () => undefined);
      flushFrames();
      h.setVisible(false);
      h.setVisible(true);
      h.dispose();
    }
    add.mockRestore();
    rem.mockRestore();
    expect(box.childElementCount).toBe(0);
    expect(liveObservers).toBe(baseObs);
    expect(observed).toBe(0);
    expect(liveCanvasCharts()).toBe(0);
    expect(frames.size).toBe(0);
    expect(added).toBeGreaterThan(0);
    expect(removed).toBe(added);
  });
});

describe("selection", () => {
  it("Bar: click and Enter select the category", () => {
    const keys: string[] = [];
    const { box, h } = mount(BAR_RENDERER, barArrow(), (s) => keys.push(s.key));
    const canvas = box.querySelector("canvas") as HTMLCanvasElement;
    expect(canvas.tabIndex).toBe(0);
    // Plot spans most of the width; the last band is at the right edge.
    canvas.dispatchEvent(new MouseEvent("click", { clientX: W - 40, clientY: H / 2, bubbles: true }));
    canvas.dispatchEvent(new MouseEvent("click", { clientX: 60, clientY: H / 2, bubbles: true }));
    expect(keys).toEqual(["Sector D", "Sector A"]);
    canvas.dispatchEvent(new FocusEvent("focus"));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(keys.at(-1)).toBe("Sector B");
    h.dispose();
  });

  it("Choropleth: click on a country selects its ISO3; ocean clicks select nothing", () => {
    const keys: string[] = [];
    const { box, h } = mount(CHOROPLETH_RENDERER, choroArrow(), (s) => keys.push(s.key));
    const canvas = box.querySelector("canvas") as HTMLCanvasElement;
    const { minLon, maxLon, minLat, maxLat } = OUTLINE_BOUNDS;
    const scale = Math.min(W / (maxLon - minLon), (H - 4) / (maxLat - minLat));
    const ox = (W - (maxLon - minLon) * scale) / 2;
    const oy = (H - (maxLat - minLat) * scale) / 2;
    const at = (lon: number, lat: number): MouseEvent => new MouseEvent("click", { clientX: ox + (lon - minLon) * scale, clientY: oy + (maxLat - lat) * scale, bubbles: true });
    canvas.dispatchEvent(at(-50, -10));
    canvas.dispatchEvent(at(-30, 0));
    canvas.dispatchEvent(at(78, 22));
    expect(keys).toEqual(["BRA", "IND"]);
    h.dispose();
  });
});

// ---- visual pass: formats, labels, legends, sync, Kpi tiles ----

describe("value formats and label helpers", () => {
  it("formats bp, multiples, signed %, compact, signed and month dates (U+2212 minus)", () => {
    expect(fmtValue(42.4, "bp")).toBe("42 bp");
    expect(fmtValue(1.234, "x")).toBe("1.2×");
    expect(fmtValue(0.0345, "spct")).toBe("+3.5%");
    expect(fmtValue(-0.0345, "spct")).toBe("−3.5%");
    expect(fmtValue(1_250_000, "compact")).toBe("1.3M");
    expect(fmtValue(0.5, "signed")).toBe("+0.50");
    expect(fmtValue(Date.UTC(2026, 2, 31), "date")).toBe("Mar 26");
    const ticks = dateTicks(Date.UTC(2025, 11, 31), Date.UTC(2026, 10, 30), 6);
    expect(ticks.length).toBeGreaterThan(2);
    expect(ticks.every((t) => new Date(t).getUTCDate() === 1)).toBe(true);
  });

  it("spreads colliding labels apart within bounds", () => {
    const ys = spread([50, 52, 53, 200], 14, 0, 210);
    const sorted = [...ys].sort((a, b) => a - b);
    for (let i = 1; i < sorted.length; i += 1) expect((sorted[i] ?? 0) - (sorted[i - 1] ?? 0)).toBeGreaterThanOrEqual(14 - 1e-9);
    expect(Math.max(...ys)).toBeLessThanOrEqual(210);
  });
});

describe("chart labelling", () => {
  it("Bar: sparse bars carry value labels; a labelled benchmark guide; legend values follow the keyboard", () => {
    texts = [];
    const { box, h } = mount(BAR_RENDERER, barArrow());
    expect(texts).toContain("12.0%");
    expect(texts.some((t) => t.startsWith("Benchmark"))).toBe(true);
    const values = (): string[] => [...box.querySelectorAll(".sq-chart__legend-value")].map((n) => n.textContent ?? "");
    const canvas = box.querySelector("canvas") as HTMLCanvasElement;
    canvas.dispatchEvent(new FocusEvent("focus"));
    expect(values()).toEqual(["12.0%", "40.0%"]);
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
    expect(values()).toEqual(["−5.0%", "10.0%"]);
    h.dispose();
  });

  it("Bar histogram: quantile guides, the highlighted bar's tag and a tiered legend", () => {
    texts = [];
    const cats = Array.from({ length: 20 }, (_, b) => `${b * 5}–${b * 5 + 5}`);
    const arrow = buildArrow(
      { category: utf8(cats), n: f64(cats.map((_, i) => (i * 7) % 5)) },
      {
        ...meta,
        render: {
          range: [0, 100],
          highlight: cats[16],
          highlightLabel: "Demo Co 17 84.3",
          marked: { categories: [cats[10], cats[12]], label: "Peers" },
          xGuides: [{ value: 52.1, label: "Median 52.1" }],
          xBands: [{ from: 40, to: 66, label: "Interquartile" }],
          series: [{ column: "n", label: "Universe" }],
        },
      },
    );
    const { box, h } = mount(BAR_RENDERER, arrow);
    expect(texts).toEqual(expect.arrayContaining(["Median 52.1", "Demo Co 17 84.3", "Interquartile"]));
    expect([...box.querySelectorAll(".sq-chart__legend-label")].map((n) => n.textContent)).toEqual(["Universe", "Peers", "Demo Co 17 84.3"]);
    h.dispose();
  });

  it("Line: clips to xRange with overflow notes, labels x guides, shows notes then hovered values", () => {
    texts = [];
    const x = Array.from({ length: 101 }, (_, i) => -1 + i / 25);
    const arrow = buildArrow(
      { x: f64(x), a: f64(x.map((v) => Math.exp(-(v * v)))) },
      { ...meta, render: { xFormat: "pct", xRange: [-0.5, 0.5], edges: { right: "3 above +50%" }, xGuides: [{ value: 0.1, label: "Index 10%" }], series: [{ column: "a", label: "Total", note: "median +1.0%" }] } },
    );
    const { box, h } = mount(LINE_RENDERER, arrow);
    expect(texts).toEqual(expect.arrayContaining(["Index 10%", "3 above +50% ›"]));
    const value = (): string => box.querySelector(".sq-chart__legend-value")?.textContent ?? "";
    expect(value()).toBe("median +1.0%");
    const canvas = box.querySelector("canvas") as HTMLCanvasElement;
    canvas.dispatchEvent(new FocusEvent("focus"));
    // Keyboard walk starts at the first visible point (x = −48%), not the clipped −100%, and ends
    // at the last visible one (+48%).
    expect(value()).toBe(fmtValue(Math.exp(-(0.48 ** 2)), undefined));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "End" }));
    expect(value()).toBe(fmtValue(Math.exp(-(0.48 ** 2)), undefined));
    h.dispose();
  });

  it("Radar: each axis label carries the security value and the peer value", () => {
    texts = [];
    const { h } = mount(RADAR_RENDERER, radarArrow());
    expect(texts).toEqual(expect.arrayContaining(["VALUE", "80.00", " / 50.00"]));
    h.dispose();
  });

  it("Choropleth: the tooltip names country, value and known_at; the selected country gets a value tag", async () => {
    texts = [];
    const arrow = buildArrow(
      { iso3: utf8(["BRA", "USA"]), value: f64([4.6, 2.9]), label: utf8(["Brazil", "United States"]), known_at: date([Date.UTC(2026, 10, 17), Date.UTC(2026, 10, 14)]) },
      { ...meta, render: { scale: "sequential", unit: "%", legendTitle: "CPI inflation, %" } },
    );
    const box = document.createElement("div");
    document.body.append(box);
    const h = CHOROPLETH_RENDERER.render(box, arrow, { selected: "BRA" }, () => undefined);
    expect(texts).toEqual(expect.arrayContaining(["Brazil 4.6%", "CPI INFLATION, %", "No data"]));
    const canvas = box.querySelector("canvas") as HTMLCanvasElement;
    canvas.dispatchEvent(new FocusEvent("focus"));
    await new Promise((r) => setTimeout(r, 90));
    expect(visibleTooltip()).toBe("Brazil · 4.6% · known 2026-11-17");
    h.dispose();
    expect(visibleTooltip()).toBeUndefined();
  });
});

describe("crosshair sync bus (option sync)", () => {
  it("delivers to the other members of the same app root and group only; leave releases", () => {
    const appA = document.createElement("div");
    appA.className = "sq-app";
    const appB = document.createElement("div");
    appB.className = "sq-app";
    const mk = (root: HTMLElement): HTMLElement => {
      const c = document.createElement("div");
      root.append(c);
      return c;
    };
    document.body.append(appA, appB);
    const got: string[] = [];
    const sink = (name: string) => ({ crosshair: (t: number | undefined) => got.push(`${name}:${t ?? "-"}`), range: (f: number, to: number) => got.push(`${name}:${f}-${to}`) });
    const a1 = joinSync(mk(appA), "pair", sink("a1"));
    const a2 = joinSync(mk(appA), "pair", sink("a2"));
    const a3 = joinSync(mk(appA), "other", sink("a3"));
    const b1 = joinSync(mk(appB), "pair", sink("b1"));
    expect(joinSync(document.createElement("div"), "pair", sink("x"))).toBeUndefined();
    a1?.crosshair(100);
    a1?.range(1, 5, 10);
    a1?.crosshair(undefined);
    expect(got).toEqual(["a2:100", "a2:1-5", "a2:-"]);
    expect(syncMembers(appA, "pair")).toBe(2);
    for (const l of [a1, a2, a3, b1]) l?.leave();
    expect(syncMembers(appA, "pair")).toBe(0);
    expect(syncMembers(appB, "pair")).toBe(0);
  });
});

describe("Kpi hero tiles", () => {
  it("delta, tone and sparkline per tile; plain rows stay backward compatible", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const tiles = buildArrow(
      { label: utf8(["Final score", "Rank"]), value: f64([84.3, 1]), display: utf8(["84.3", "1 / 50"]), delta: utf8(["+12.8 vs Nov", "−2 places vs Nov"]), spark: utf8(["60,71.5,84.3", ""]) },
      meta,
    );
    const h = KPI_RENDERER.render(box, tiles, {});
    expect(box.querySelector(".sq-out-kpi--tiles")).not.toBeNull();
    expect([...box.querySelectorAll(".ui-stat__delta")].map((n) => n.className)).toEqual(["ui-stat__delta ui-tone--up", "ui-stat__delta ui-tone--down"]);
    expect(box.querySelectorAll(".ui-spark").length).toBe(1);
    h.update(buildArrow({ label: utf8(["A"]), value: f64([1]) }, meta));
    expect(box.querySelector(".sq-out-kpi--tiles")).toBeNull();
    expect(box.querySelector(".ui-stat__value")?.textContent).toBe("1.00");
    h.dispose();
    expect(box.childElementCount).toBe(0);
    expect(sparkValues("1, 2.5,−3")).toEqual([1, 2.5, -3]);
    expect(sparkValues([1, 2])).toEqual([1, 2]);
  });
});
