// Shared test double for the "lightweight-charts" module. Lightweight Charts cannot paint under jsdom
// (no 2D canvas), so every widget test replaces the module with this recorder:
//
//   vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
//
// Every call on the fake chart, series, panes, price scales and time scale is recorded in `lwc.calls`, so a
// test can assert on options (e.g. that every colour is normalised) without a real canvas.
// Geometry is linear and deterministic: x = logical * 10, y = 500 - price.

export interface FakeCall {
  readonly target: string;
  readonly method: string;
  readonly args: readonly unknown[];
}

type Handler = (...args: unknown[]) => void;

const state = {
  calls: [] as FakeCall[],
  charts: [] as FakeChart[],
  nextId: 1,
};

function record(target: string, method: string, args: readonly unknown[]): void {
  state.calls.push({ target, method, args });
}

function merge(into: Record<string, unknown>, from: unknown): void {
  if (from === null || typeof from !== "object") return;
  for (const [k, v] of Object.entries(from as Record<string, unknown>)) {
    if (v !== null && typeof v === "object" && !Array.isArray(v)) {
      const cur = into[k];
      const next: Record<string, unknown> = cur !== null && typeof cur === "object" ? (cur as Record<string, unknown>) : {};
      merge(next, v);
      into[k] = next;
    } else {
      into[k] = v;
    }
  }
}

export class FakePriceLine {
  readonly opts: Record<string, unknown> = {};
  constructor(
    private readonly owner: string,
    opts: unknown,
  ) {
    merge(this.opts, opts);
  }
  applyOptions(opts: unknown): void {
    record(this.owner + ".priceLine", "applyOptions", [opts]);
    merge(this.opts, opts);
  }
  options(): Record<string, unknown> {
    return this.opts;
  }
}

export class FakeSeries {
  readonly id: string;
  readonly opts: Record<string, unknown> = {};
  data: unknown[] = [];
  readonly updates: unknown[] = [];
  readonly primitives: unknown[] = [];
  readonly priceLines: FakePriceLine[] = [];
  removed = false;
  constructor(
    readonly chart: FakeChart,
    readonly type: string,
    opts: unknown,
    readonly paneIndex: number,
  ) {
    this.id = `series${state.nextId++}`;
    merge(this.opts, opts);
  }
  seriesType(): string {
    return this.type;
  }
  setData(data: unknown[]): void {
    record(this.id, "setData", [data]);
    this.data = [...data];
  }
  update(item: unknown): void {
    record(this.id, "update", [item]);
    this.updates.push(item);
    const t = (item as { time?: unknown }).time;
    const last = this.data[this.data.length - 1] as { time?: unknown } | undefined;
    if (last !== undefined && last.time === t) this.data[this.data.length - 1] = item;
    else this.data.push(item);
  }
  applyOptions(opts: unknown): void {
    record(this.id, "applyOptions", [opts]);
    merge(this.opts, opts);
  }
  options(): Record<string, unknown> {
    return this.opts;
  }
  attachPrimitive(p: unknown): void {
    record(this.id, "attachPrimitive", [p]);
    this.primitives.push(p);
    const prim = p as { attached?: (param: unknown) => void };
    prim.attached?.({
      chart: this.chart,
      series: this,
      requestUpdate: () => record(this.id, "requestUpdate", []),
      horzScaleBehavior: {},
    });
  }
  detachPrimitive(p: unknown): void {
    record(this.id, "detachPrimitive", [p]);
    const i = this.primitives.indexOf(p);
    if (i >= 0) this.primitives.splice(i, 1);
    (p as { detached?: () => void }).detached?.();
  }
  createPriceLine(opts: unknown): FakePriceLine {
    record(this.id, "createPriceLine", [opts]);
    const line = new FakePriceLine(this.id, opts);
    this.priceLines.push(line);
    return line;
  }
  removePriceLine(line: FakePriceLine): void {
    record(this.id, "removePriceLine", [line]);
    const i = this.priceLines.indexOf(line);
    if (i >= 0) this.priceLines.splice(i, 1);
  }
  priceToCoordinate(p: number): number | null {
    return Number.isFinite(p) ? 500 - p : null;
  }
  coordinateToPrice(y: number): number | null {
    return Number.isFinite(y) ? 500 - y : null;
  }
  priceScale(): FakePriceScale {
    return new FakePriceScale(this.id);
  }
  dataByIndex(i: number): unknown {
    return this.data[i] ?? null;
  }
  barsInLogicalRange(): null {
    return null;
  }
  moveToPane(i: number): void {
    record(this.id, "moveToPane", [i]);
  }
}

export class FakePriceScale {
  readonly opts: Record<string, unknown> = {};
  constructor(private readonly owner: string) {}
  applyOptions(opts: unknown): void {
    record(this.owner + ".priceScale", "applyOptions", [opts]);
    merge(this.opts, opts);
  }
  options(): Record<string, unknown> {
    return this.opts;
  }
  width(): number {
    return 60;
  }
}

export class FakeTimeScale {
  visibleRange: { from: number; to: number } | null = null;
  logicalRange: { from: number; to: number } | null = null;
  readonly rangeHandlers = new Set<Handler>();
  readonly logicalHandlers = new Set<Handler>();
  readonly opts: Record<string, unknown> = {};
  constructor(private readonly owner: string) {}
  applyOptions(opts: unknown): void {
    record(this.owner + ".timeScale", "applyOptions", [opts]);
    merge(this.opts, opts);
  }
  options(): Record<string, unknown> {
    return this.opts;
  }
  setVisibleRange(r: { from: number; to: number }): void {
    record(this.owner + ".timeScale", "setVisibleRange", [r]);
    this.visibleRange = { ...r };
    for (const h of [...this.rangeHandlers]) h({ ...r });
  }
  getVisibleRange(): { from: number; to: number } | null {
    return this.visibleRange === null ? null : { ...this.visibleRange };
  }
  setVisibleLogicalRange(r: { from: number; to: number }): void {
    record(this.owner + ".timeScale", "setVisibleLogicalRange", [r]);
    this.logicalRange = { ...r };
    for (const h of [...this.logicalHandlers]) h({ ...r });
  }
  getVisibleLogicalRange(): { from: number; to: number } | null {
    return this.logicalRange === null ? null : { ...this.logicalRange };
  }
  subscribeVisibleTimeRangeChange(h: Handler): void {
    this.rangeHandlers.add(h);
  }
  unsubscribeVisibleTimeRangeChange(h: Handler): void {
    this.rangeHandlers.delete(h);
  }
  subscribeVisibleLogicalRangeChange(h: Handler): void {
    this.logicalHandlers.add(h);
  }
  unsubscribeVisibleLogicalRangeChange(h: Handler): void {
    this.logicalHandlers.delete(h);
  }
  readonly sizeHandlers = new Set<Handler>();
  subscribeSizeChange(h: Handler): void {
    this.sizeHandlers.add(h);
  }
  unsubscribeSizeChange(h: Handler): void {
    this.sizeHandlers.delete(h);
  }
  /** Test hook: the chart laid out at a new size (autoSize / ResizeObserver). */
  emitSize(width: number, height: number): void {
    for (const h of [...this.sizeHandlers]) h(width, height);
  }
  logicalToCoordinate(l: number): number | null {
    return Number.isFinite(l) ? l * 10 : null;
  }
  coordinateToLogical(x: number): number | null {
    return Number.isFinite(x) ? x / 10 : null;
  }
  timeToCoordinate(): number | null {
    return null;
  }
  coordinateToTime(): null {
    return null;
  }
  fitContent(): void {
    record(this.owner + ".timeScale", "fitContent", []);
  }
  scrollToPosition(pos: number): void {
    record(this.owner + ".timeScale", "scrollToPosition", [pos]);
  }
  scrollToRealTime(): void {
    record(this.owner + ".timeScale", "scrollToRealTime", []);
  }
  resetTimeScale(): void {
    record(this.owner + ".timeScale", "resetTimeScale", []);
  }
  scrollPosition(): number {
    return 0;
  }
  width(): number {
    return 800;
  }
  height(): number {
    return 24;
  }
  /** Test hook: a user-initiated range change (drag / wheel). */
  emitUserRange(r: { from: number; to: number }): void {
    this.visibleRange = { ...r };
    for (const h of [...this.rangeHandlers]) h({ ...r });
  }
}

export class FakePane {
  readonly primitives: unknown[] = [];
  constructor(
    private readonly chart: FakeChart,
    private readonly index: number,
  ) {}
  paneIndex(): number {
    return this.index;
  }
  getSeries(): FakeSeries[] {
    return this.chart.series.filter((s) => s.paneIndex === this.index && !s.removed);
  }
  setHeight(h: number): void {
    record(this.chart.id + ".pane" + this.index, "setHeight", [h]);
  }
  getHeight(): number {
    return 100;
  }
  setStretchFactor(f: number): void {
    record(this.chart.id + ".pane" + this.index, "setStretchFactor", [f]);
  }
  attachPrimitive(p: unknown): void {
    record(this.chart.id + ".pane" + this.index, "attachPrimitive", [p]);
    this.primitives.push(p);
  }
  detachPrimitive(p: unknown): void {
    record(this.chart.id + ".pane" + this.index, "detachPrimitive", [p]);
  }
  getHTMLElement(): HTMLElement | null {
    return null;
  }
  priceScale(): FakePriceScale {
    return new FakePriceScale(this.chart.id + ".pane" + this.index);
  }
}

export class FakeChart {
  readonly id: string;
  readonly opts: Record<string, unknown> = {};
  readonly series: FakeSeries[] = [];
  readonly crosshairHandlers = new Set<Handler>();
  readonly clickHandlers = new Set<Handler>();
  readonly dblClickHandlers = new Set<Handler>();
  readonly ts: FakeTimeScale;
  readonly paneList: FakePane[] = [];
  removed = false;
  crosshair: { price: number; time: unknown; series: unknown } | null = null;
  constructor(
    readonly container: HTMLElement,
    opts: unknown,
  ) {
    this.id = `chart${state.nextId++}`;
    merge(this.opts, opts);
    this.ts = new FakeTimeScale(this.id);
    this.paneList.push(new FakePane(this, 0));
    const el = document.createElement("div");
    el.className = "fake-lwc";
    container.append(el);
  }
  addSeries(def: { type: string }, opts?: unknown, paneIndex = 0): FakeSeries {
    record(this.id, "addSeries", [def, opts, paneIndex]);
    while (this.paneList.length <= paneIndex) this.paneList.push(new FakePane(this, this.paneList.length));
    const s = new FakeSeries(this, def.type, opts, paneIndex);
    this.series.push(s);
    return s;
  }
  removeSeries(s: FakeSeries): void {
    record(this.id, "removeSeries", [s]);
    s.removed = true;
  }
  applyOptions(opts: unknown): void {
    record(this.id, "applyOptions", [opts]);
    merge(this.opts, opts);
  }
  options(): Record<string, unknown> {
    return this.opts;
  }
  timeScale(): FakeTimeScale {
    return this.ts;
  }
  priceScale(id: string): FakePriceScale {
    return new FakePriceScale(this.id + ".priceScale." + id);
  }
  panes(): FakePane[] {
    return [...this.paneList];
  }
  removePane(i: number): void {
    record(this.id, "removePane", [i]);
  }
  subscribeCrosshairMove(h: Handler): void {
    this.crosshairHandlers.add(h);
  }
  unsubscribeCrosshairMove(h: Handler): void {
    this.crosshairHandlers.delete(h);
  }
  subscribeClick(h: Handler): void {
    this.clickHandlers.add(h);
  }
  unsubscribeClick(h: Handler): void {
    this.clickHandlers.delete(h);
  }
  subscribeDblClick(h: Handler): void {
    this.dblClickHandlers.add(h);
  }
  unsubscribeDblClick(h: Handler): void {
    this.dblClickHandlers.delete(h);
  }
  setCrosshairPosition(price: number, time: unknown, series: unknown): void {
    record(this.id, "setCrosshairPosition", [price, time, series]);
    this.crosshair = { price, time, series };
  }
  clearCrosshairPosition(): void {
    record(this.id, "clearCrosshairPosition", []);
    this.crosshair = null;
  }
  takeScreenshot(): HTMLCanvasElement {
    record(this.id, "takeScreenshot", []);
    const canvas = document.createElement("canvas");
    canvas.width = 800;
    canvas.height = 400;
    // jsdom has no canvas encoder: return a tiny PNG-signature blob.
    Object.defineProperty(canvas, "toBlob", {
      value: (cb: (b: Blob | null) => void, type?: string) =>
        cb(new Blob([new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])], { type: type ?? "image/png" })),
    });
    return canvas;
  }
  resize(w: number, h: number): void {
    record(this.id, "resize", [w, h]);
  }
  autoSize(): void {}
  chartElement(): HTMLElement {
    return this.container;
  }
  remove(): void {
    record(this.id, "remove", []);
    this.removed = true;
    this.crosshairHandlers.clear();
    this.clickHandlers.clear();
    this.dblClickHandlers.clear();
    this.ts.rangeHandlers.clear();
    this.ts.logicalHandlers.clear();
    this.ts.sizeHandlers.clear();
    for (const el of [...this.container.querySelectorAll(".fake-lwc")]) el.remove();
  }
  /** Test hook: simulate the pointer over the chart (`time` undefined = pointer left). */
  emitCrosshair(param: { time?: unknown; point?: { x: number; y: number }; logical?: number; seriesData?: Map<unknown, unknown> }): void {
    for (const h of [...this.crosshairHandlers]) h({ seriesData: new Map(), ...param });
  }
}

/** The recorder shared by every fake chart in the current test file. */
export const lwc = {
  get calls(): readonly FakeCall[] {
    return state.calls;
  },
  get charts(): readonly FakeChart[] {
    return state.charts;
  },
  liveCharts(): FakeChart[] {
    return state.charts.filter((c) => !c.removed);
  },
  reset(): void {
    state.calls = [];
    state.charts = [];
  },
  /** Every string value under a key containing "color" (any case) in every recorded call's arguments. */
  colorsPassed(): string[] {
    const out: string[] = [];
    const seen = new Set<unknown>();
    const walk = (v: unknown, key: string, depth: number): void => {
      if (depth > 6 || v === null || v === undefined) return;
      if (typeof v === "string") {
        if (/colou?r/i.test(key)) out.push(v);
        return;
      }
      if (typeof v !== "object" || seen.has(v)) return;
      if (v instanceof FakeSeries || v instanceof FakeChart || v instanceof FakePriceLine) return;
      seen.add(v);
      if (Array.isArray(v)) {
        for (const item of v) walk(item, key, depth + 1);
        return;
      }
      for (const [k, item] of Object.entries(v as Record<string, unknown>)) {
        if (typeof item === "function") continue;
        walk(item, k, depth + 1);
      }
    };
    for (const c of state.calls) for (const a of c.args) walk(a, "", 0);
    return out;
  },
};

/** Matches the two colour forms Lightweight Charts may receive (§4.4.5). */
export const CHART_COLOR_RE = /^#[0-9a-f]{6}$|^rgba\(\d{1,3}, \d{1,3}, \d{1,3}, (0|1|0?\.\d{1,3})\)$/;

/** Module factory for vi.mock("lightweight-charts", ...). */
export function fakeLightweightCharts(): Record<string, unknown> {
  return {
    createChart(container: HTMLElement, opts?: unknown): FakeChart {
      record("module", "createChart", [opts]);
      const chart = new FakeChart(container, opts);
      state.charts.push(chart);
      return chart;
    },
    CandlestickSeries: { type: "Candlestick" },
    BarSeries: { type: "Bar" },
    LineSeries: { type: "Line" },
    AreaSeries: { type: "Area" },
    BaselineSeries: { type: "Baseline" },
    HistogramSeries: { type: "Histogram" },
    ColorType: { Solid: "solid", VerticalGradient: "gradient" },
    CrosshairMode: { Normal: 0, Magnet: 1, Hidden: 2, MagnetOHLC: 3 },
    LineStyle: { Solid: 0, Dotted: 1, Dashed: 2, LargeDashed: 3, SparseDotted: 4 },
    LineType: { Simple: 0, WithSteps: 1, Curved: 2 },
    PriceScaleMode: { Normal: 0, Logarithmic: 1, Percentage: 2, IndexedTo100: 3 },
    LastPriceAnimationMode: { Disabled: 0, Continuous: 1, OnDataUpdate: 2 },
    TickMarkType: { Year: 0, Month: 1, DayOfMonth: 2, Time: 3, TimeWithSeconds: 4 },
    MismatchDirection: { NearestLeft: -1, None: 0, NearestRight: 1 },
    PriceLineSource: { LastBar: 0, LastVisible: 1 },
    TrackingModeExitMode: { OnTouchEnd: 0, OnNextTap: 1 },
    isBusinessDay: () => false,
    isUTCTimestamp: (t: unknown) => typeof t === "number",
  };
}
