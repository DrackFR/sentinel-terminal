// Shared Canvas 2D plumbing for the Bar / Line / Radar / Choropleth renderers (SPEC-0016 §4.5):
// token colours via the UI kit `readToken`, a DPR-aware canvas sized by a `ResizeObserver`, paint
// coalesced on rAF and paused while hidden, a DOM legend, a hover tooltip (UI kit `attachTooltip`
// on a small anchor that follows the hovered item) and keyboard focus/selection of items.
import { attachTooltip, fmtNumber, readToken } from "../../../../ui";
import { Disposer, el } from "../../shared/dom";

// ---- colours ----

export type Rgba = readonly [number, number, number, number];
const FN_RGBA = "rgba";

/** Parses a token value (`#rrggbb`, `#rgb` or the functional rgb/rgba notation) into RGBA. */
export function parseColor(value: string): Rgba {
  const v = value.trim();
  if (v.startsWith("#")) {
    const hex = v.slice(1);
    const full = hex.length === 3 ? [...hex].map((c) => c + c).join("") : hex.slice(0, 6);
    const n = Number.parseInt(full, 16);
    if (Number.isFinite(n)) return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const m = /\(([^)]*)\)/.exec(v);
  if (m !== null) {
    const parts = (m[1] ?? "").split(/[\s,/]+/).filter((s) => s !== "").map(Number);
    return [parts[0] ?? 0, parts[1] ?? 0, parts[2] ?? 0, parts[3] ?? 1];
  }
  return [0, 0, 0, 0];
}

/** CSS colour string for canvas / chart-engine APIs (built at runtime from parsed tokens). */
export function cssColor(c: Rgba, alpha = c[3]): string {
  return `${FN_RGBA}(${Math.round(c[0])}, ${Math.round(c[1])}, ${Math.round(c[2])}, ${Math.round(alpha * 1000) / 1000})`;
}

/** Token value with a different alpha (e.g. a series colour at 16% for an area fill). */
export function tokenAlpha(name: `--${string}`, alpha: number): string {
  return cssColor(parseColor(readToken(name)), alpha);
}

/** Linear interpolation between two parsed colours. */
export function mix(a: Rgba, b: Rgba, t: number): Rgba {
  const k = Math.max(0, Math.min(1, t));
  return [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, a[3] + (b[3] - a[3]) * k];
}

export type SeriesColor = `series-${1 | 2 | 3 | 4 | 5 | 6 | 7 | 8}` | "up" | "down" | "text-muted" | "accent";
const NAMED = new Set(["series-1", "series-2", "series-3", "series-4", "series-5", "series-6", "series-7", "series-8", "up", "down", "text-muted", "accent"]);

/** Token name for a series: an explicit colour option, else `--series-{i+1}` in fixed order. */
export function seriesToken(index: number, color?: unknown): `--${string}` {
  if (typeof color === "string" && NAMED.has(color)) return `--${color}`;
  return `--series-${(index % 8) + 1}`;
}

// ---- fonts & text ----

export function font(size: "--fs-micro" | "--fs-label" | "--fs-data" = "--fs-micro", weight = 400): string {
  return `${weight} ${readToken(size) || "10px"} ${readToken("--font-ui")}`;
}

/** Text truncated with an ellipsis to fit `max` CSS pixels. */
export function fitText(ctx: CanvasRenderingContext2D, text: string, max: number): string {
  if (max <= 0) return "";
  if (ctx.measureText(text).width <= max) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (ctx.measureText(`${text.slice(0, mid)}…`).width <= max) lo = mid;
    else hi = mid - 1;
  }
  return lo === 0 ? "" : `${text.slice(0, lo)}…`;
}

// ---- scales ----

/** "Nice" tick values covering [lo, hi] (about `count` ticks). */
export function niceTicks(lo: number, hi: number, count = 5): number[] {
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) return [];
  if (lo === hi) {
    const pad = Math.abs(lo) > 0 ? Math.abs(lo) * 0.1 : 1;
    lo -= pad;
    hi += pad;
  }
  const raw = (hi - lo) / Math.max(1, count);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const step = (norm < 1.5 ? 1 : norm < 3 ? 2 : norm < 7 ? 5 : 10) * mag;
  const dp = Math.max(0, -Math.floor(Math.log10(step)) + 1);
  const out: number[] = [];
  for (let i = Math.floor(lo / step + 1e-9); i <= Math.ceil(hi / step - 1e-9); i += 1) {
    const v = Number((i * step).toFixed(dp));
    out.push(v === 0 ? 0 : v);
  }
  return out;
}

export type ValueFormat = "pct" | "pct1" | "num" | "num0" | "num1" | "num2" | "int";

/** Axis/tooltip number text (U+2212 minus, grouped, `pct` = fraction × 100). */
export function fmtValue(v: number, fmt: ValueFormat | undefined, step?: number): string {
  if (!Number.isFinite(v)) return "—";
  switch (fmt) {
    case "pct":
    case "pct1": {
      const dp = fmt === "pct1" ? 1 : step !== undefined ? Math.max(0, Math.min(2, -Math.floor(Math.log10(Math.abs(step * 100) || 1)))) : 1;
      return `${fmtNumber(v * 100, { dp })}%`;
    }
    case "num0":
    case "int":
      return fmtNumber(v, { dp: 0 });
    case "num1":
      return fmtNumber(v, { dp: 1 });
    case "num2":
      return fmtNumber(v, { dp: 2 });
    default: {
      if (step !== undefined) return fmtNumber(v, { dp: Math.max(0, Math.min(4, -Math.floor(Math.log10(Math.abs(step) || 1)))) });
      return fmtNumber(v, { dp: Math.abs(v) >= 100 ? 0 : 2 });
    }
  }
}

// ---- options ----

export function obj(v: unknown): Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

export interface SeriesOpt {
  readonly column: string;
  readonly label: string;
  readonly color?: string;
  readonly fill?: boolean;
  readonly dashed?: boolean;
}

/** `series` option entries (invalid entries skipped). */
export function seriesOpts(v: unknown): SeriesOpt[] {
  if (!Array.isArray(v)) return [];
  const out: SeriesOpt[] = [];
  for (const raw of v) {
    const o = obj(raw);
    if (typeof o["column"] !== "string") continue;
    out.push({
      column: o["column"],
      label: typeof o["label"] === "string" ? o["label"] : o["column"],
      ...(typeof o["color"] === "string" ? { color: o["color"] } : {}),
      ...(o["fill"] === true ? { fill: true } : {}),
      ...(o["dashed"] === true ? { dashed: true } : {}),
    });
  }
  return out;
}

// ---- legend ----

export interface LegendItem {
  readonly label: string;
  readonly token: `--${string}`;
  readonly dashed?: boolean;
  /** Swatch shape: line (default for lines) or a filled block (bars, areas). */
  readonly shape?: "line" | "block";
}

export function legendEl(items: readonly LegendItem[]): HTMLElement {
  const row = el("div", "sq-chart__legend");
  for (const it of items) {
    const item = el("span", "sq-chart__legend-item");
    const sw = el("span", `sq-chart__swatch sq-chart__swatch--${it.shape ?? "line"}${it.dashed === true ? " is-dashed" : ""}`);
    sw.style.setProperty("--sq-swatch", `var(${it.token})`);
    item.append(sw, el("span", "sq-chart__legend-label", it.label));
    row.append(item);
  }
  return row;
}

// ---- the canvas chart surface ----

export interface Size {
  readonly w: number;
  readonly h: number;
}

export interface PaintState {
  readonly hover: number;
  readonly focus: number;
  readonly focused: boolean;
}

/** One chart's geometry and paint logic. Coordinates are CSS pixels within the plot canvas. */
export interface PlotModel {
  paint(ctx: CanvasRenderingContext2D, size: Size, state: PaintState): void;
  /** Index of the item under (x, y) after the last paint, or -1. */
  hit(x: number, y: number): number;
  /** Number of hoverable/focusable items. */
  count(): number;
  /** Selection key of item i (undefined = not selectable). */
  key(i: number): string | undefined;
  tip(i: number): string;
  /** Tooltip anchor point of item i (CSS px in the plot). */
  anchor(i: number): { x: number; y: number };
}

export interface CanvasChart {
  readonly root: HTMLElement;
  setModel(model: PlotModel, legend: readonly LegendItem[]): void;
  setVisible(visible: boolean): void;
  dispose(): void;
}

/** Test hook: number of live chart surfaces (listeners/observers released on dispose). */
let live = 0;
export function liveCanvasCharts(): number {
  return live;
}

export function mountCanvasChart(
  container: HTMLElement,
  opts: { readonly kind: string; readonly label: string; readonly onSelect?: ((key: string) => void) | undefined },
  model: PlotModel,
  legend: readonly LegendItem[],
): CanvasChart {
  const d = new Disposer();
  live += 1;
  d.add(() => (live -= 1));
  const root = el("div", `sq-chart sq-chart--${opts.kind}`);
  const legendHost = el("div", "sq-chart__legend-host");
  const plot = el("div", "sq-chart__plot");
  const canvas = el("canvas", "sq-chart__canvas");
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", opts.label);
  const tipAnchor = el("span", "sq-chart__tip");
  plot.append(canvas, tipAnchor);
  root.append(legendHost, plot);
  container.append(root);

  let current = model;
  let visible = true;
  let frame = 0;
  let hover = -1;
  let focus = -1;
  let focused = false;
  let tipText = "";
  const selectable = opts.onSelect !== undefined;
  canvas.tabIndex = 0;
  if (selectable) canvas.classList.add("is-selectable");

  const size = (): Size => ({ w: plot.clientWidth, h: plot.clientHeight });

  const paint = (): void => {
    const { w, h } = size();
    if (w <= 0 || h <= 0) return;
    const dpr = globalThis.devicePixelRatio || 1;
    const pw = Math.round(w * dpr);
    const ph = Math.round(h * dpr);
    if (canvas.width !== pw || canvas.height !== ph) {
      canvas.width = pw;
      canvas.height = ph;
      canvas.style.setProperty("width", `${w}px`);
      canvas.style.setProperty("height", `${h}px`);
    }
    const ctx = canvas.getContext("2d");
    if (ctx === null) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    current.paint(ctx, { w, h }, { hover, focus, focused });
  };

  const request = (): void => {
    if (!visible) return;
    if (frame !== 0) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      paint();
    });
  };

  const cancelFrame = (): void => {
    if (frame !== 0) cancelAnimationFrame(frame);
    frame = 0;
  };

  // Tooltip: the kit tooltip is anchored to a 1px element moved to the active item.
  d.add(attachTooltip(tipAnchor, () => tipText, { delayMs: 60 }));
  const showTip = (i: number): void => {
    tipAnchor.dispatchEvent(new Event("mouseleave"));
    if (i < 0 || i >= current.count()) {
      tipText = "";
      return;
    }
    tipText = current.tip(i);
    const a = current.anchor(i);
    tipAnchor.style.setProperty("left", `${Math.round(a.x)}px`);
    tipAnchor.style.setProperty("top", `${Math.round(a.y)}px`);
    tipAnchor.dispatchEvent(new Event("mouseenter"));
  };

  const setHover = (i: number): void => {
    if (i === hover) return;
    hover = i;
    canvas.classList.toggle("is-pointing", selectable && i >= 0 && current.key(i) !== undefined);
    showTip(i);
    request();
  };

  const local = (ev: MouseEvent): { x: number; y: number } => {
    const r = canvas.getBoundingClientRect();
    return { x: ev.clientX - r.left, y: ev.clientY - r.top };
  };
  d.on<MouseEvent>(canvas, "mousemove", (ev) => {
    const p = local(ev);
    setHover(current.hit(p.x, p.y));
  });
  d.on(canvas, "mouseleave", () => setHover(-1));
  d.on<MouseEvent>(canvas, "click", (ev) => {
    const p = local(ev);
    const i = current.hit(p.x, p.y);
    const key = i >= 0 ? current.key(i) : undefined;
    if (key !== undefined) {
      focus = i;
      opts.onSelect?.(key);
      request();
    }
  });
  d.on(canvas, "focus", () => {
    focused = true;
    if (focus < 0 && current.count() > 0) focus = 0;
    request();
  });
  d.on(canvas, "blur", () => {
    focused = false;
    showTip(-1);
    request();
  });
  d.on<KeyboardEvent>(canvas, "keydown", (ev) => {
    const n = current.count();
    if (n === 0) return;
    let next = focus;
    if (ev.key === "ArrowRight" || ev.key === "ArrowDown") next = (focus + 1 + n) % n;
    else if (ev.key === "ArrowLeft" || ev.key === "ArrowUp") next = (focus - 1 + n) % n;
    else if (ev.key === "Home") next = 0;
    else if (ev.key === "End") next = n - 1;
    else if (ev.key === "Enter" || ev.key === " ") {
      const key = focus >= 0 ? current.key(focus) : undefined;
      if (key !== undefined) {
        ev.preventDefault();
        opts.onSelect?.(key);
      }
      return;
    } else if (ev.key === "Escape") {
      showTip(-1);
      return;
    } else return;
    ev.preventDefault();
    focus = next;
    showTip(focus);
    request();
  });

  // Resize repaints synchronously (observer callbacks run after layout, before paint), so a frame
  // never shows a canvas sized for a previous layout.
  const ro =
    typeof ResizeObserver === "function"
      ? new ResizeObserver(() => {
          if (!visible) return;
          cancelFrame();
          paint();
        })
      : undefined;
  ro?.observe(plot);
  d.add(() => ro?.disconnect());
  d.add(cancelFrame);

  const setLegend = (items: readonly LegendItem[]): void => {
    legendHost.replaceChildren();
    if (items.length >= 2) legendHost.append(legendEl(items));
  };
  setLegend(legend);
  paint();

  return {
    root,
    setModel(m, items) {
      current = m;
      if (hover >= m.count()) hover = -1;
      if (focus >= m.count()) focus = -1;
      setLegend(items);
      if (visible) {
        cancelFrame();
        paint();
      }
    },
    setVisible(v) {
      if (v === visible) return;
      visible = v;
      root.hidden = !v;
      if (!v) {
        cancelFrame();
        ro?.unobserve(plot);
        setHover(-1);
        return;
      }
      ro?.observe(plot);
      paint();
    },
    dispose() {
      showTip(-1);
      d.dispose();
      canvas.width = 0;
      canvas.height = 0;
      root.remove();
    },
  };
}

/** Plot rectangle inside a canvas after reserving axis gutters. */
export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

/** Recessive horizontal grid + y tick labels (left gutter) for a value scale. */
export function paintYAxis(ctx: CanvasRenderingContext2D, r: Rect, ticks: readonly number[], toY: (v: number) => number, fmt: ValueFormat | undefined): void {
  const step = ticks.length > 1 ? Math.abs((ticks[1] ?? 0) - (ticks[0] ?? 0)) : undefined;
  ctx.font = font("--fs-micro");
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  ctx.lineWidth = 1;
  for (const t of ticks) {
    const y = Math.round(toY(t)) + 0.5;
    ctx.strokeStyle = readToken(t === 0 ? "--line" : "--line-soft");
    ctx.beginPath();
    ctx.moveTo(r.x, y);
    ctx.lineTo(r.x + r.w, y);
    ctx.stroke();
    ctx.fillStyle = readToken("--text-faint");
    ctx.fillText(fmtValue(t, fmt, step), r.x - 6, y);
  }
}

/** Width needed by the y tick labels. */
export function yGutter(ctx: CanvasRenderingContext2D, ticks: readonly number[], fmt: ValueFormat | undefined): number {
  const step = ticks.length > 1 ? Math.abs((ticks[1] ?? 0) - (ticks[0] ?? 0)) : undefined;
  ctx.font = font("--fs-micro");
  let m = 0;
  for (const t of ticks) m = Math.max(m, ctx.measureText(fmtValue(t, fmt, step)).width);
  return Math.ceil(m) + 10;
}

/** Focus ring (accent line) around a rectangle. */
export function focusRing(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number): void {
  ctx.save();
  ctx.strokeStyle = readToken("--accent-line");
  ctx.lineWidth = 1;
  ctx.setLineDash([]);
  ctx.strokeRect(Math.round(x) - 1.5, Math.round(y) - 1.5, Math.round(w) + 3, Math.round(h) + 3);
  ctx.restore();
}
