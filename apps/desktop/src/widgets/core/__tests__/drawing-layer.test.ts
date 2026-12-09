// @vitest-environment jsdom
// Drawing layer (SPEC-0008 §4.4, §4.4.2, §7 "G drawings", "Drawing scope and undo (A2)", "the left toolbar
// exposes the 12 tools of §4.4 in order"). Driven through a host object over the shared chart double.
import { type Mock, afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import type { IChartApi, ISeriesApi, ISeriesPrimitive, SeriesType, Time } from "lightweight-charts";
import * as LWC from "lightweight-charts";
import type { UserStateStore } from "../../../registry/contracts";
import { allocBars, type Bars, type ChartInterval, type PriceAdjustmentMode, type ScopeClass } from "../chart/core/types";
import { createDrawingLayer } from "../chart/drawings/layer";
import type { DrawingLayer, DrawingLayerHost } from "../chart/drawings/layer-types";
import { DRAWINGS_NS } from "../chart/drawings/persist";
import type { RenderTarget } from "../chart/drawings/primitive";
import { DRAWING_TOOLS } from "../chart/drawings/tools";
import type { Drawing, DrawingKind } from "../chart/drawings/types";
import { CHART_TOKENS, type ChartPalette } from "../chart/theme";
import { createLocalStorageUserState, createMemoryUserState } from "../data/user-state";
import { CHART_COLOR_RE, type FakeChart, type FakeSeries, lwc } from "./helpers/fake-lwc";

const FIGI_A = "FIGTEST00001";
const FIGI_B = "FIGTEST00002";
const T0 = 1_767_225_600; // 2026-01-01T00:00:00Z
const DAY = 86_400;

// ------------------------------------------------------------------------------------------------
// Harness
// ------------------------------------------------------------------------------------------------

/** A palette of distinct normalised colours, built at runtime (no literals in sources). */
function testPalette(overrides: Partial<Record<string, string | null>> = {}): ChartPalette {
  const out: Record<string, string | null> = {};
  CHART_TOKENS.forEach((t, i) => {
    out[t] = `#${(0x203040 + i * 0x050505).toString(16).padStart(6, "0")}`;
  });
  return { ...out, ...overrides } as ChartPalette;
}

/** n daily bars: close 150 + i, open close − 1, high close + 2, low close − 3. */
function makeBars(n = 100): Bars {
  const b = allocBars(n);
  for (let i = 0; i < n; i++) {
    const c = 150 + i;
    b.time[i] = T0 + i * DAY;
    b.open[i] = c - 1;
    b.high[i] = c + 2;
    b.low[i] = c - 3;
    b.close[i] = c;
    b.volume[i] = 1000;
  }
  return b;
}

interface Harness {
  readonly layer: DrawingLayer;
  readonly host: DrawingLayerHost;
  readonly root: HTMLElement;
  readonly plotEl: HTMLElement;
  readonly toolbarEl: HTMLElement;
  readonly chart: FakeChart;
  readonly series: FakeSeries;
  readonly statements: [string, string | undefined][];
  history: number;
  palette: ChartPalette;
  interval: ChartInterval;
  bars: Bars;
}

function rect(w: number, h: number): DOMRect {
  return { left: 0, top: 0, right: w, bottom: h, width: w, height: h, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
}

function setup(store: UserStateStore = createMemoryUserState()): Harness {
  const root = document.createElement("div");
  const toolbarEl = document.createElement("div");
  const plotEl = document.createElement("div");
  root.append(toolbarEl, plotEl);
  document.body.append(root);
  plotEl.getBoundingClientRect = () => rect(800, 500);
  const chart = LWC.createChart(plotEl, { layout: { attributionLogo: false } }) as unknown as FakeChart;
  const series = chart.addSeries({ type: "Candlestick" });
  const h = {
    statements: [] as [string, string | undefined][],
    history: 0,
    palette: testPalette(),
    interval: "D" as ChartInterval,
    bars: makeBars(),
  };
  const host: DrawingLayerHost = {
    chart: chart as unknown as IChartApi,
    series: series as unknown as ISeriesApi<SeriesType>,
    plotEl,
    toolbarEl,
    getBars: () => h.bars,
    getInterval: () => h.interval,
    getPalette: () => h.palette,
    getSeriesKind: () => "ohlc",
    store,
    statement: (lead, rest) => h.statements.push([lead, rest]),
    onHistoryChange: () => {
      h.history++;
    },
    zoomReset: vi.fn(),
  };
  const layer = createDrawingLayer(host);
  root.addEventListener("keydown", (ev) => {
    if (layer.handleKey(ev)) {
      ev.preventDefault();
      ev.stopPropagation();
    }
  });
  return Object.assign(h, { layer, host, root, plotEl, toolbarEl, chart, series });
}

function ptr(el: HTMLElement, type: string, x: number, y: number): void {
  el.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, pointerId: 1, bubbles: true, cancelable: true }));
}

function click(h: Harness, x: number, y: number): void {
  ptr(h.plotEl, "pointerdown", x, y);
  ptr(h.plotEl, "pointerup", x, y);
}

function drag(h: Harness, from: [number, number], to: [number, number], steps: number): void {
  ptr(h.plotEl, "pointerdown", from[0], from[1]);
  for (let i = 1; i <= steps; i++) {
    ptr(h.plotEl, "pointermove", from[0] + ((to[0] - from[0]) * i) / steps, from[1] + ((to[1] - from[1]) * i) / steps);
  }
  ptr(h.plotEl, "pointerup", to[0], to[1]);
}

function key(target: HTMLElement, k: string, init: KeyboardEventInit = {}): KeyboardEvent {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(ev);
  return ev;
}

function alt(target: HTMLElement, letter: string): KeyboardEvent {
  return key(target, letter.toLowerCase(), { altKey: true, code: `Key${letter.toUpperCase()}` });
}

function ctx(figi = FIGI_A, scope: ScopeClass = "D", mode: PriceAdjustmentMode = "SplitAdjusted") {
  return { figi, scope, mode };
}

/** Pixel of bar logical l: x = 10·l; of price p: y = 500 − p (fake chart geometry). */
const X = (l: number): number => l * 10;
const Y = (p: number): number => 500 - p;

function drawTrend(h: Harness, a: [number, number], b: [number, number]): void {
  alt(h.root, "T");
  click(h, X(a[0]), Y(a[1]));
  click(h, X(b[0]), Y(b[1]));
}

function undoDepth(layer: DrawingLayer): number {
  let n = 0;
  while (layer.undo()) n++;
  for (let i = 0; i < n; i++) layer.redo();
  return n;
}

function menuItem(id: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(`.ui-menu__item[data-id="${id}"]`);
  if (el === null) throw new Error(`menu item ${id} not open`);
  return el;
}

function openFlyout(h: Harness, tool: string): void {
  const more = h.toolbarEl.querySelector<HTMLElement>(`[data-tool="${tool}"] .dl-tool__more`);
  if (more === null) throw new Error(`no flyout for ${tool}`);
  more.click();
}

function primitiveOf(h: Harness): ISeriesPrimitive<Time> {
  return h.series.primitives[0] as ISeriesPrimitive<Time>;
}

interface StubCtx {
  readonly ctx: CanvasRenderingContext2D;
  readonly colors: string[];
  readonly ops: string[];
}

function stubContext(): StubCtx {
  const colors: string[] = [];
  const ops: string[] = [];
  let stroke = "";
  let fill = "";
  const noop = (name: string) => () => {
    ops.push(name);
  };
  const c = {
    get strokeStyle() {
      return stroke;
    },
    set strokeStyle(v: string) {
      stroke = v;
      colors.push(v);
    },
    get fillStyle() {
      return fill;
    },
    set fillStyle(v: string) {
      fill = v;
      colors.push(v);
    },
    lineWidth: 1,
    globalAlpha: 1,
    font: "",
    textAlign: "left",
    textBaseline: "alphabetic",
    lineCap: "butt",
    lineJoin: "miter",
    save: () => undefined,
    restore: () => undefined,
    setLineDash: () => undefined,
    beginPath: () => undefined,
    closePath: () => undefined,
    moveTo: () => undefined,
    lineTo: () => undefined,
    rect: () => undefined,
    ellipse: () => undefined,
    arc: () => undefined,
    stroke: noop("stroke"),
    fill: noop("fill"),
    strokeRect: noop("strokeRect"),
    fillRect: noop("fillRect"),
    fillText: noop("fillText"),
    measureText: (s: string) => ({ width: s.length * 6 }),
  };
  return { ctx: c as unknown as CanvasRenderingContext2D, colors, ops };
}

function stubTarget(ctx: CanvasRenderingContext2D, width = 800, height = 500): RenderTarget {
  const mediaSize = { width, height };
  return {
    useMediaCoordinateSpace: <T>(f: (s: { context: CanvasRenderingContext2D; mediaSize: typeof mediaSize }) => T): T =>
      f({ context: ctx, mediaSize }),
    useBitmapCoordinateSpace: <T>(f: (s: unknown) => T): T =>
      f({ context: ctx, mediaSize, bitmapSize: mediaSize, horizontalPixelRatio: 1, verticalPixelRatio: 1 }),
  } as unknown as RenderTarget;
}

function paint(h: Harness, ctx: CanvasRenderingContext2D): void {
  const views = primitiveOf(h).paneViews?.() ?? [];
  for (const v of views) v.renderer()?.draw(stubTarget(ctx));
}

const harnesses: Harness[] = [];
function make(store?: UserStateStore): Harness {
  const h = setup(store);
  harnesses.push(h);
  return h;
}

beforeEach(() => {
  lwc.reset();
  window.localStorage.clear();
});

afterEach(() => {
  for (const h of harnesses.splice(0)) {
    h.layer.dispose();
    h.root.remove();
  }
  document.body.replaceChildren();
  vi.useRealTimers();
});

// ------------------------------------------------------------------------------------------------
// Toolbar
// ------------------------------------------------------------------------------------------------

describe("left toolbar", () => {
  it("the left toolbar exposes the 12 tools of §4.4 in order", () => {
    const h = make();
    const buttons = [...h.toolbarEl.querySelectorAll<HTMLButtonElement>("button.dl-tool")];
    expect(buttons).toHaveLength(12);
    expect(buttons.map((b) => b.dataset["tool"])).toEqual([
      "cursor",
      "trend",
      "channel",
      "fib",
      "shapes",
      "text",
      "measure",
      "zoom",
      "magnet",
      "lock",
      "hide",
      "remove",
    ]);
    expect(buttons.map((b) => b.getAttribute("aria-label"))).toEqual([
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
    expect(buttons.map((b) => b.getAttribute("aria-keyshortcuts"))).toEqual(DRAWING_TOOLS.map((t) => t.shortcut));
    // Cursor starts active.
    expect(buttons[0]?.classList.contains("is-active")).toBe(true);
  });

  it("sub-tool flyouts are ui-kit Menus listing the §4.4 sub-tools", () => {
    const h = make();
    for (const t of DRAWING_TOOLS) {
      if (t.subTools.length < 2 || t.id === "remove") continue;
      openFlyout(h, t.id);
      const labels = [...document.querySelectorAll(".ui-menu__item .ui-menu__text")].map((e) => e.textContent);
      expect(labels).toEqual(t.subTools.map((s) => s.label));
      document.querySelector<HTMLElement>(".ui-menu__item")?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
      expect(document.querySelector(".ui-menu")).toBeNull();
    }
  });

  it("a flyout choice arms the sub-tool and marks the tool active", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    openFlyout(h, "trend");
    menuItem("hline").click();
    const btn = h.toolbarEl.querySelector('[data-tool="trend"]');
    expect(btn?.classList.contains("is-active")).toBe(true);
    click(h, X(30), Y(200));
    expect(h.layer.items().map((d) => d.kind)).toEqual(["hline"]);
    // One-shot: back to the cursor.
    expect(h.toolbarEl.querySelector('[data-tool="cursor"]')?.classList.contains("is-active")).toBe(true);
  });
});

// ------------------------------------------------------------------------------------------------
// Placement, round trip, persistence
// ------------------------------------------------------------------------------------------------

const SUBTOOL_OF: readonly [string, DrawingKind][] = DRAWING_TOOLS.flatMap((t) =>
  t.subTools.flatMap((s) => ("kind" in s ? [[t.id, s.kind] as [string, DrawingKind]] : [])),
);

function placeKind(h: Harness, tool: string, kind: DrawingKind): void {
  const t = DRAWING_TOOLS.find((x) => x.id === tool);
  if (t === undefined) throw new Error(tool);
  if (t.subTools.length > 1) {
    openFlyout(h, tool);
    menuItem(kind).click();
  } else {
    (h.toolbarEl.querySelector(`[data-tool="${tool}"]`) as HTMLElement).click();
  }
  const pts: [number, number][] = [
    [10, 200],
    [20, 230],
    [30, 210],
  ];
  const n = kind === "path" ? 3 : ["hline", "hray", "vline", "text", "price-note"].includes(kind) ? 1 : ["channel", "fib-extension", "triangle"].includes(kind) ? 3 : 2;
  for (let i = 0; i < n; i++) {
    const p = pts[i] as [number, number];
    click(h, X(p[0]), Y(p[1]));
  }
  if (kind === "path") click(h, X(30), Y(210)); // second click on the last point ends the path
  if (kind === "text" || kind === "price-note") {
    const input = document.querySelector<HTMLInputElement>(".dl-prompt input");
    if (input === null) throw new Error("text prompt not open");
    input.value = kind === "text" ? "Gap fill" : "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  }
}

describe("placement and persistence", () => {
  it("creates a trend line with two clicks in time + price space", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    const items = h.layer.items();
    expect(items).toHaveLength(1);
    expect(items[0]?.kind).toBe("trend");
    expect(items[0]?.points).toEqual([
      { t: T0 + 10 * DAY, p: 200 },
      { t: T0 + 20 * DAY, p: 250 },
    ]);
    expect(items[0]?.style.color).toBe("accent");
    expect(h.layer.canUndo()).toBe(true);
  });

  it("press-drag-release places a 2-point drawing", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "R");
    drag(h, [X(5), Y(180)], [X(15), Y(220)], 6);
    expect(h.layer.items().map((d) => [d.kind, d.points])).toEqual([
      [
        "rect",
        [
          { t: T0 + 5 * DAY, p: 180 },
          { t: T0 + 15 * DAY, p: 220 },
        ],
      ],
    ]);
  });

  it("G drawings: every tool round-trips create → serialize → reload", async () => {
    const store = createMemoryUserState();
    const h = make(store);
    await h.layer.setContext(ctx());
    for (const [tool, kind] of SUBTOOL_OF) placeKind(h, tool, kind);
    const created = h.layer.items();
    expect(created.map((d) => d.kind)).toEqual(SUBTOOL_OF.map(([, k]) => k));
    expect(new Set(created.map((d) => d.kind)).size).toBe(16);
    expect(created.find((d) => d.kind === "text")?.text).toBe("Gap fill");
    expect(created.find((d) => d.kind === "path")?.points).toHaveLength(3);
    await h.layer.flush();
    const raw = await store.get(DRAWINGS_NS, `${FIGI_A}|D|SplitAdjusted`);
    expect(raw).toBeDefined();
    const doc = JSON.parse(raw as string) as { v: number; figi: string; scope: string; mode: string; items: Drawing[] };
    expect([doc.v, doc.figi, doc.scope, doc.mode]).toEqual([1, FIGI_A, "D", "SplitAdjusted"]);
    const again = make(store);
    await again.layer.setContext(ctx());
    expect(again.layer.items()).toEqual(created);
  });

  it("saves 500 ms after the last change through C4", async () => {
    vi.useFakeTimers();
    const mem = createMemoryUserState();
    const put = vi.fn(mem.put);
    const store: UserStateStore = { get: mem.get, put, delete: mem.delete };
    const h = make(store);
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    await vi.advanceTimersByTimeAsync(499);
    expect(put).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(put).toHaveBeenCalledTimes(1);
    expect(put.mock.calls[0]?.slice(0, 2)).toEqual([DRAWINGS_NS, `${FIGI_A}|D|SplitAdjusted`]);
  });

  it.each([
    ["C4", () => createMemoryUserState()],
    ["the localStorage fallback", () => createLocalStorageUserState(window.localStorage)],
  ])("drawings persist per FIGI through %s and reload after the security changes away and back", async (name, mk) => {
    const store = mk();
    const h = make(store);
    await h.layer.setContext(ctx(FIGI_A));
    drawTrend(h, [10, 200], [20, 250]);
    const a = h.layer.items();
    await h.layer.setContext(ctx(FIGI_B));
    expect(h.layer.items()).toEqual([]);
    drawTrend(h, [30, 220], [40, 260]);
    const b = h.layer.items();
    await h.layer.setContext(ctx(FIGI_A));
    expect(h.layer.items()).toEqual(a);
    await h.layer.setContext(ctx(FIGI_B));
    expect(h.layer.items()).toEqual(b);
    if (name !== "C4") {
      expect(window.localStorage.getItem(`sentinel.v1.chart.drawings.${FIGI_A}|D|SplitAdjusted`)).not.toBeNull();
      expect(window.localStorage.getItem(`sentinel.v1.chart.drawings.${FIGI_B}|D|SplitAdjusted`)).not.toBeNull();
    }
    // A fresh mount (reload) sees the same sets.
    await h.layer.flush();
    const again = make(store);
    await again.layer.setContext(ctx(FIGI_A));
    expect(again.layer.items()).toEqual(a);
  });
});

// ------------------------------------------------------------------------------------------------
// Scope (A2)
// ------------------------------------------------------------------------------------------------

describe("Drawing scope and undo (A2)", () => {
  it("D set survives D → W → D, is absent on 1m (scope I with its own set), Raw loads the Raw set; exact keys", async () => {
    const mem = createMemoryUserState();
    const keys: string[] = [];
    const store: UserStateStore = {
      get: mem.get,
      put: (ns, k, json) => {
        keys.push(k);
        return mem.put(ns, k, json);
      },
      delete: mem.delete,
    };
    const h = make(store);
    await h.layer.setContext(ctx(FIGI_A, "D", "SplitAdjusted"));
    drawTrend(h, [10, 200], [20, 250]);
    const daily = h.layer.items();
    // D → W: same scope class, the set stays.
    h.interval = "W";
    await h.layer.setContext(ctx(FIGI_A, "D", "SplitAdjusted"));
    expect(h.layer.items()).toEqual(daily);
    // W → 1m: scope I has its own (empty) set.
    h.interval = "1m";
    await h.layer.setContext(ctx(FIGI_A, "I", "SplitAdjusted"));
    expect(h.layer.items()).toEqual([]);
    drawTrend(h, [12, 210], [18, 230]);
    const intraday = h.layer.items();
    // → D again: the daily set reloads.
    h.interval = "D";
    await h.layer.setContext(ctx(FIGI_A, "D", "SplitAdjusted"));
    expect(h.layer.items()).toEqual(daily);
    // Split adj. → Raw loads the Raw set (empty), which then gets its own drawing.
    await h.layer.setContext(ctx(FIGI_A, "D", "Raw"));
    expect(h.layer.items()).toEqual([]);
    drawTrend(h, [40, 190], [50, 240]);
    const raw = h.layer.items();
    await h.layer.flush();
    await h.layer.setContext(ctx(FIGI_A, "I", "SplitAdjusted"));
    expect(h.layer.items()).toEqual(intraday);
    await h.layer.setContext(ctx(FIGI_A, "D", "Raw"));
    expect(h.layer.items()).toEqual(raw);
    expect(new Set(keys)).toEqual(new Set([`${FIGI_A}|D|SplitAdjusted`, `${FIGI_A}|I|SplitAdjusted`, `${FIGI_A}|D|Raw`]));
    expect(await mem.get(DRAWINGS_NS, `${FIGI_A}|D|SplitAdjusted`)).toContain('"mode":"SplitAdjusted"');
    expect(await mem.get(DRAWINGS_NS, `${FIGI_A}|D|Raw`)).toContain('"mode":"Raw"');
  });

  it("a 30-event drag pushes exactly one entry and a click without movement pushes none", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    expect(undoDepth(h.layer)).toBe(1);
    // Body of the (selected) line at its midpoint: logical 15, price 225.
    drag(h, [X(15), Y(225)], [X(16), Y(235)], 30);
    expect(undoDepth(h.layer)).toBe(2);
    expect(h.layer.items()[0]?.points).toEqual([
      { t: T0 + 11 * DAY, p: 210 },
      { t: T0 + 21 * DAY, p: 260 },
    ]);
    click(h, X(16), Y(235));
    expect(undoDepth(h.layer)).toBe(2);
    // Pressing and releasing on the body with zero-length moves pushes nothing either.
    drag(h, [X(16), Y(235)], [X(16), Y(235)], 5);
    expect(undoDepth(h.layer)).toBe(2);
  });

  it("a handle drag moves one point and pushes one entry", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    drag(h, [X(20), Y(250)], [X(25), Y(270)], 12);
    expect(h.layer.items()[0]?.points).toEqual([
      { t: T0 + 10 * DAY, p: 200 },
      { t: T0 + 25 * DAY, p: 270 },
    ]);
    expect(undoDepth(h.layer)).toBe(2);
  });

  it("undo/redo cover create, move, lock and delete; changing the security clears both stacks", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    const states: (readonly Drawing[])[] = [h.layer.items()];
    drawTrend(h, [10, 200], [20, 250]); // create
    states.push(h.layer.items());
    drag(h, [X(15), Y(225)], [X(17), Y(225)], 4); // move
    states.push(h.layer.items());
    alt(h.root, "L"); // lock the selection
    states.push(h.layer.items());
    expect(h.layer.items()[0]?.locked).toBe(true);
    alt(h.root, "L"); // unlock
    states.push(h.layer.items());
    key(h.root, "Delete"); // delete
    states.push(h.layer.items());
    expect(h.layer.items()).toEqual([]);
    for (let i = states.length - 2; i >= 0; i--) {
      expect(h.layer.undo()).toBe(true);
      expect(h.layer.items()).toEqual(states[i]);
    }
    expect(h.layer.canUndo()).toBe(false);
    for (let i = 1; i < states.length; i++) {
      expect(h.layer.redo()).toBe(true);
      expect(h.layer.items()).toEqual(states[i]);
    }
    expect(h.layer.canRedo()).toBe(false);
    // A → B → C, undo, then a new edit clears redo.
    h.layer.undo();
    expect(h.layer.canRedo()).toBe(true);
    drawTrend(h, [30, 200], [35, 210]);
    expect(h.layer.canRedo()).toBe(false);
    h.layer.undo();
    expect(h.layer.canUndo() && h.layer.canRedo()).toBe(true);
    const calls = h.history;
    await h.layer.setContext(ctx(FIGI_B));
    expect(h.layer.canUndo()).toBe(false);
    expect(h.layer.canRedo()).toBe(false);
    expect(h.history).toBeGreaterThan(calls);
  });

  it("a scope change clears both stacks too", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    expect(h.layer.canUndo()).toBe(true);
    await h.layer.setContext(ctx(FIGI_A, "I"));
    expect(h.layer.canUndo()).toBe(false);
  });

  it("onHistoryChange fires only when availability changes", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    const start = h.history;
    drawTrend(h, [10, 200], [20, 250]);
    expect(h.history).toBe(start + 1); // undo became available
    drawTrend(h, [30, 200], [35, 250]);
    expect(h.history).toBe(start + 1); // still available: no call
    h.layer.undo();
    expect(h.history).toBe(start + 2); // redo became available
  });
});

// ------------------------------------------------------------------------------------------------
// Locked drawings, remove, hide
// ------------------------------------------------------------------------------------------------

describe("locked drawings and Remove", () => {
  it("a locked drawing is selectable but never moved, dragged or removed; Remove all reports the locked count", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    alt(h.root, "L");
    const locked = h.layer.items();
    drag(h, [X(15), Y(225)], [X(18), Y(240)], 5);
    drag(h, [X(20), Y(250)], [X(25), Y(270)], 5);
    expect(h.layer.items()).toEqual(locked);
    const del = key(h.root, "Delete");
    expect(del.defaultPrevented).toBe(true);
    expect(h.layer.items()).toEqual(locked);
    expect(h.statements.at(-1)?.[0]).toBe("This drawing is locked.");
    // A second, unlocked drawing; Remove all via the toolbar with the confirm Menu.
    drawTrend(h, [30, 200], [40, 220]);
    key(h.root, "Escape"); // clear the selection
    (h.toolbarEl.querySelector('[data-tool="remove"]') as HTMLElement).click();
    expect(menuItem("remove-selected").classList.contains("is-disabled")).toBe(true);
    menuItem("remove-all").click();
    expect(document.querySelector(".ui-menu__label")?.textContent).toBe("Remove all drawings?");
    menuItem("confirm-remove-all").click();
    expect(h.layer.items()).toEqual(locked);
    expect(h.statements.at(-1)).toEqual(["1 locked drawing was kept.", undefined]);
  });

  it("Lock without a selection locks / unlocks all drawings", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    drawTrend(h, [30, 200], [40, 250]);
    key(h.root, "Escape");
    (h.toolbarEl.querySelector('[data-tool="lock"]') as HTMLElement).click();
    expect(h.layer.items().every((d) => d.locked)).toBe(true);
    expect(h.toolbarEl.querySelector('[data-tool="lock"]')?.classList.contains("is-on")).toBe(true);
    alt(h.root, "L");
    expect(h.layer.items().some((d) => d.locked)).toBe(false);
  });

  it("Hide all toggles rendering only (items unchanged, nothing painted, nothing hit)", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    const before = h.layer.items();
    alt(h.root, "D");
    expect(h.layer.items()).toBe(before);
    const s = stubContext();
    paint(h, s.ctx);
    expect(s.ops).toEqual([]);
    drag(h, [X(15), Y(225)], [X(18), Y(240)], 5);
    expect(h.layer.items()).toBe(before);
    alt(h.root, "D");
    const s2 = stubContext();
    paint(h, s2.ctx);
    expect(s2.ops).toContain("stroke");
  });
});

// ------------------------------------------------------------------------------------------------
// Keyboard routing (spy on a document-level listener)
// ------------------------------------------------------------------------------------------------

describe("keyboard: Esc / Ctrl+Z consumed only under the §4.4 conditions", () => {
  let docSpy: Mock<(key: string) => void>;
  const onDoc = (ev: Event): void => {
    docSpy((ev as KeyboardEvent).key);
  };
  beforeEach(() => {
    docSpy = vi.fn<(key: string) => void>();
    document.addEventListener("keydown", onDoc);
  });
  afterEach(() => {
    document.removeEventListener("keydown", onDoc);
  });

  it("Esc propagates with nothing in progress, is consumed while drawing or with a selection", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    key(h.root, "Escape");
    expect(docSpy).toHaveBeenCalledTimes(1);
    // In-progress drawing: one point placed.
    alt(h.root, "T");
    click(h, X(10), Y(200));
    const esc = key(h.root, "Escape");
    expect(esc.defaultPrevented).toBe(true);
    expect(docSpy).toHaveBeenCalledTimes(1);
    expect(h.layer.items()).toEqual([]);
    // Back on the cursor: Esc reaches the shell again.
    key(h.root, "Escape");
    expect(docSpy).toHaveBeenCalledTimes(2);
    // With a selection: consumed once (clears it), the second Esc propagates.
    drawTrend(h, [10, 200], [20, 250]);
    key(h.root, "Escape");
    expect(docSpy).toHaveBeenCalledTimes(2);
    key(h.root, "Escape");
    expect(docSpy).toHaveBeenCalledTimes(3);
  });

  it("Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y are consumed only when the relevant stack is non-empty", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    key(h.root, "z", { ctrlKey: true });
    key(h.root, "Z", { ctrlKey: true, shiftKey: true });
    key(h.root, "y", { ctrlKey: true });
    expect(docSpy).toHaveBeenCalledTimes(3);
    drawTrend(h, [10, 200], [20, 250]);
    const redoEmpty = key(h.root, "y", { ctrlKey: true });
    expect(redoEmpty.defaultPrevented).toBe(false);
    expect(docSpy).toHaveBeenCalledTimes(4);
    const u = key(h.root, "z", { ctrlKey: true });
    expect(u.defaultPrevented).toBe(true);
    expect(h.layer.items()).toEqual([]);
    expect(docSpy).toHaveBeenCalledTimes(4);
    key(h.root, "z", { ctrlKey: true }); // undo stack now empty → shell layout undo
    expect(docSpy).toHaveBeenCalledTimes(5);
    const r = key(h.root, "Z", { ctrlKey: true, shiftKey: true });
    expect(r.defaultPrevented).toBe(true);
    expect(h.layer.items()).toHaveLength(1);
    h.layer.undo();
    key(h.root, "y", { ctrlKey: true });
    expect(h.layer.items()).toHaveLength(1);
    expect(docSpy).toHaveBeenCalledTimes(5);
  });

  it("Delete / Backspace are consumed only with a selection; tool shortcuts are consumed", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    key(h.root, "Delete");
    key(h.root, "Backspace");
    expect(docSpy).toHaveBeenCalledTimes(2);
    drawTrend(h, [10, 200], [20, 250]);
    expect(docSpy).toHaveBeenCalledTimes(2); // Alt+T was consumed
    key(h.root, "Backspace");
    expect(h.layer.items()).toEqual([]);
    expect(docSpy).toHaveBeenCalledTimes(2);
    for (const l of ["V", "T", "H", "P", "F", "R", "X", "M", "Z", "G", "L", "D"]) {
      expect(alt(h.root, l).defaultPrevented).toBe(true);
    }
    expect(docSpy).toHaveBeenCalledTimes(2);
  });

  it("never consumes the shell keys", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    const shellKeys: [string, KeyboardEventInit][] = [
      ["k", { ctrlKey: true }],
      ["`", {}],
      ["§", {}],
      ["F1", {}],
      ["Tab", {}],
      ["ArrowLeft", { shiftKey: true }],
      ["ArrowUp", { altKey: true }],
      ["ArrowUp", { ctrlKey: true, altKey: true }],
      ["t", { ctrlKey: true }],
      ["w", { ctrlKey: true }],
      ["Tab", { ctrlKey: true }],
      ["s", { ctrlKey: true }],
    ];
    for (const [k, init] of shellKeys) expect(key(h.root, k, init).defaultPrevented).toBe(false);
    expect(docSpy).toHaveBeenCalledTimes(shellKeys.length);
    expect(h.layer.items()).toHaveLength(1);
  });
});

// ------------------------------------------------------------------------------------------------
// Magnet, zoom, rendering, lifecycle
// ------------------------------------------------------------------------------------------------

describe("magnet, zoom and measure", () => {
  it("Strong magnet snaps a placed point to the nearest O/H/L/C of the bar at T[i]", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "G"); // weak
    alt(h.root, "G"); // strong
    expect(h.toolbarEl.querySelector('[data-tool="magnet"]')?.classList.contains("is-on")).toBe(true);
    alt(h.root, "H");
    click(h, X(10.3), Y(400)); // bar 10: O 159, H 162, L 157, C 160 → high is nearest to 400
    expect(h.layer.items()[0]?.points).toEqual([{ t: T0 + 10 * DAY, p: 162 }]);
  });

  it("Weak magnet snaps within 8 px only", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "G"); // weak
    alt(h.root, "H");
    click(h, X(10), Y(167)); // 5 px from the high 162
    alt(h.root, "H");
    click(h, X(10), Y(180)); // 18 px away: raw
    expect(h.layer.items().map((d) => d.points[0]?.p)).toEqual([162, 180]);
  });

  it("Box zoom (tool 8) sets the visible logical range; Reset zoom calls the host", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "Z");
    drag(h, [X(10), Y(200)], [X(30), Y(250)], 5);
    const call = lwc.calls.filter((c) => c.method === "setVisibleLogicalRange").at(-1);
    expect(call?.args[0]).toEqual({ from: 10, to: 30 });
    expect(h.layer.items()).toEqual([]);
    expect(h.toolbarEl.querySelector('[data-tool="cursor"]')?.classList.contains("is-active")).toBe(true);
    openFlyout(h, "zoom");
    menuItem("zoom-reset").click();
    expect(h.host.zoomReset).toHaveBeenCalledTimes(1);
  });

  it("chart scroll/scale are off during a gesture and restored after", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "T");
    ptr(h.plotEl, "pointerdown", X(10), Y(200));
    expect(h.chart.opts["handleScroll"]).toBe(false);
    ptr(h.plotEl, "pointerup", X(10), Y(200));
    expect(h.chart.opts["handleScroll"]).toBe(true);
  });

  it("measure draws Δ price, Δ %, bars and Δ time", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "M");
    click(h, X(10), Y(100));
    click(h, X(20), Y(121));
    const s = stubContext();
    const texts: string[] = [];
    (s.ctx as unknown as { fillText: (t: string) => void }).fillText = (t: string) => texts.push(t);
    paint(h, s.ctx);
    expect(texts).toContain("21.00 (21.00 %) · 10 bars · 10.0 d");
  });
});

describe("rendering", () => {
  it("paints with normalised colours only and resolves token names from host.getPalette()", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    for (const [tool, kind] of SUBTOOL_OF) placeKind(h, tool, kind);
    const s = stubContext();
    paint(h, s.ctx);
    expect(s.colors.length).toBeGreaterThan(20);
    for (const c of s.colors) expect(c).toMatch(CHART_COLOR_RE);
    expect(s.colors).toContain(h.palette.accent);
    expect(s.colors).toContain(h.palette.text);
    // Nothing reachable from the attached primitive carries a stored token name.
    for (const c of lwc.colorsPassed()) expect(c).toMatch(CHART_COLOR_RE);
  });

  it("a token that resolves to null draws nothing for that role; repaint() re-reads the palette", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    key(h.root, "Escape"); // no selection handles
    h.palette = testPalette({ accent: null });
    const before = stubContext();
    paint(h, before.ctx);
    expect(before.ops).toContain("stroke"); // still the old palette until repaint()
    const updates = lwc.calls.filter((c) => c.method === "requestUpdate").length;
    h.layer.repaint();
    expect(lwc.calls.filter((c) => c.method === "requestUpdate").length).toBe(updates + 1);
    const after = stubContext();
    paint(h, after.ctx);
    expect(after.ops).toEqual([]);
    expect(after.colors).toEqual([]);
  });

  it("the selection shows its handles", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    drawTrend(h, [10, 200], [20, 250]);
    const arcs: [number, number, number][] = [];
    const s = stubContext();
    (s.ctx as unknown as { arc: (x: number, y: number, r: number) => void }).arc = (x, y, r) => arcs.push([x, y, r]);
    paint(h, s.ctx);
    expect(arcs).toEqual([
      [X(10), Y(200), 4.5],
      [X(20), Y(250), 4.5],
    ]);
  });
});

describe("lifecycle", () => {
  it("setVisible(false) stops redraw requests until setVisible(true)", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    const count = (): number => lwc.calls.filter((c) => c.method === "requestUpdate").length;
    h.layer.setVisible(false);
    const n = count();
    drawTrend(h, [10, 200], [20, 250]);
    h.layer.repaint();
    expect(count()).toBe(n);
    h.layer.setVisible(true);
    expect(count()).toBe(n + 1);
    h.layer.setVisible(true);
    expect(count()).toBe(n + 1);
  });

  it("dispose detaches the primitive, removes the toolbar and every pointer listener", async () => {
    const store = createMemoryUserState();
    const h = setup(store);
    await h.layer.setContext(ctx());
    expect(lwc.calls.some((c) => c.method === "attachPrimitive")).toBe(true);
    drawTrend(h, [10, 200], [20, 250]);
    await h.layer.flush();
    h.layer.dispose();
    expect(lwc.calls.some((c) => c.method === "detachPrimitive")).toBe(true);
    expect(h.series.primitives).toHaveLength(0);
    expect(h.toolbarEl.childElementCount).toBe(0);
    alt(h.root, "T");
    click(h, X(30), Y(200));
    click(h, X(40), Y(200));
    expect(h.layer.items()).toHaveLength(1);
    expect(await store.get(DRAWINGS_NS, `${FIGI_A}|D|SplitAdjusted`)).toBeDefined();
    h.root.remove();
  });

  it("20 create/dispose cycles leave no toolbar nodes, primitives or menus behind", async () => {
    const store = createMemoryUserState();
    for (let i = 0; i < 20; i++) {
      const h = setup(store);
      await h.layer.setContext(ctx());
      openFlyout(h, "trend");
      h.layer.dispose();
      expect(h.series.primitives).toHaveLength(0);
      h.root.remove();
    }
    expect(document.querySelectorAll(".dl-toolbar")).toHaveLength(0);
    expect(document.querySelectorAll(".ui-menu")).toHaveLength(0);
  });

  it("the text tool asks for text in a ui TextInput popover; Esc cancels without a drawing", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "X");
    click(h, X(10), Y(200));
    const input = document.querySelector<HTMLInputElement>(".dl-prompt .ui-input__field");
    expect(input).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(document.querySelector(".dl-prompt")).toBeNull();
    expect(h.layer.items()).toEqual([]);
    expect(h.layer.canUndo()).toBe(false);
  });

  it("an over-cap save reports the statement through host.statement", async () => {
    const h = make();
    await h.layer.setContext(ctx());
    alt(h.root, "X");
    for (let i = 0; i < 160; i++) {
      alt(h.root, "X");
      click(h, X(10), Y(200));
      const input = document.querySelector<HTMLInputElement>(".dl-prompt input");
      if (input === null) throw new Error("prompt");
      input.value = "x".repeat(450);
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    }
    await h.layer.flush();
    const last = h.statements.at(-1);
    expect(last?.[0]).toBe("Drawings exceed 64 KB for this security.");
    expect(last?.[1]).toMatch(/^The \d+ oldest drawings were not saved\.$/);
  });
});

describe("setContext races", () => {
  it("a later context wins over a load still in flight; the same context awaits the in-flight load", async () => {
    const store = createMemoryUserState();
    const seed = make(store);
    await seed.layer.setContext(ctx(FIGI_A));
    drawTrend(seed, [10, 200], [20, 250]);
    const a = seed.layer.items();
    await seed.layer.setContext(ctx(FIGI_B));
    drawTrend(seed, [30, 200], [40, 250]);
    const b = seed.layer.items();
    await seed.layer.flush();

    const h = make(store);
    const first = h.layer.setContext(ctx(FIGI_A));
    const second = h.layer.setContext(ctx(FIGI_B));
    await Promise.all([first, second]);
    expect(h.layer.items()).toEqual(b);
    const p = h.layer.setContext(ctx(FIGI_A));
    await h.layer.setContext(ctx(FIGI_A));
    expect(h.layer.items()).toEqual(a);
    await p;
  });
});
