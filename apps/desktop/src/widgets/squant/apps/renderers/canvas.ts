// Shared Canvas 2D plumbing for the Bar / Line / Radar / Choropleth renderers (SPEC-0016 §4.5):
// token colours via the UI kit `readToken`, a DPR-aware canvas sized by a `ResizeObserver`, paint
// coalesced on rAF and paused while hidden, a DOM legend, a hover tooltip (UI kit `attachTooltip`
// on a small anchor that follows the hovered item), keyboard focus/selection of items and the
// accessibility layer of `./a11y` (one focus stop, live announcements, "Open as table").
import { Statement, attachTooltip, fmtNumber, readToken } from "../../../../ui";
import { Disposer, el } from "../../shared/dom";
import { COLOR_TOKENS, type OutputRenderer } from "../contracts";
import { chartA11y } from "./a11y";

// ---- colours ----
// Colour strings are built only by the audited `shared/colour.ts` (token names in, strings out).
export { type Rgba, cssColor, mix, parseColor, tokenAlpha } from "../../shared/colour";

const NAMED: ReadonlySet<string> = new Set(COLOR_TOKENS);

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

/**
 * Value formats: `pct`/`pct1` (fraction × 100), `spct` (signed %), `bp` (basis points), `x`
 * (multiple, "1.4×"), `compact` (1.2K / 3.4M), `signed` (+1.20), `date` (epoch ms → "Mar 26"),
 * `num`/`num0..2`/`int`.
 */
export type ValueFormat = "pct" | "pct1" | "spct" | "num" | "num0" | "num1" | "num2" | "int" | "bp" | "x" | "compact" | "signed" | "date";
const FORMATS: ReadonlySet<string> = new Set(["pct", "pct1", "spct", "num", "num0", "num1", "num2", "int", "bp", "x", "compact", "signed", "date"]);

/** A `format`-style option value, or undefined. */
export function fmtOpt(v: unknown): ValueFormat | undefined {
  return typeof v === "string" && FORMATS.has(v) ? (v as ValueFormat) : undefined;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const stepDp = (step: number | undefined, max: number): number | undefined =>
  step !== undefined ? Math.max(0, Math.min(max, -Math.floor(Math.log10(Math.abs(step) || 1)))) : undefined;

/** Axis/tooltip number text (U+2212 minus, grouped, `pct` = fraction × 100). */
export function fmtValue(v: number, fmt: ValueFormat | undefined, step?: number): string {
  if (!Number.isFinite(v)) return "—";
  switch (fmt) {
    case "pct":
    case "pct1": {
      const dp = fmt === "pct1" ? 1 : (stepDp(step !== undefined ? step * 100 : undefined, 2) ?? 1);
      return `${fmtNumber(v * 100, { dp })}%`;
    }
    case "spct": {
      const dp = stepDp(step !== undefined ? step * 100 : undefined, 2) ?? 1;
      return `${v > 0 ? "+" : ""}${fmtNumber(v * 100, { dp })}%`;
    }
    case "bp":
      return `${fmtNumber(v, { dp: stepDp(step, 1) ?? 0 })} bp`;
    case "x":
      return `${fmtNumber(v, { dp: stepDp(step, 2) ?? 1 })}×`;
    case "compact":
      return fmtNumber(v, { compact: true });
    case "signed":
      return `${v > 0 ? "+" : ""}${fmtNumber(v, { dp: stepDp(step, 3) ?? 2 })}`;
    case "date": {
      const d = new Date(v);
      return `${MONTHS[d.getUTCMonth()] ?? ""} ${String(d.getUTCFullYear()).slice(2)}`;
    }
    case "num0":
    case "int":
      return fmtNumber(v, { dp: 0 });
    case "num1":
      return fmtNumber(v, { dp: 1 });
    case "num2":
      return fmtNumber(v, { dp: 2 });
    default: {
      if (step !== undefined) return fmtNumber(v, { dp: stepDp(step, 4) ?? 2 });
      return fmtNumber(v, { dp: Math.abs(v) >= 100 ? 0 : 2 });
    }
  }
}

/** Ticks for an epoch-ms axis: month starts (every 1, 2, 3, 6 or 12 months) inside [lo, hi]. */
export function dateTicks(lo: number, hi: number, maxCount: number): number[] {
  if (!Number.isFinite(lo) || !Number.isFinite(hi) || hi <= lo) return [];
  const months = (hi - lo) / (30.44 * 86_400_000);
  const every = [1, 2, 3, 6, 12, 24].find((k) => months / k <= Math.max(1, maxCount)) ?? 24;
  const d = new Date(lo);
  let y = d.getUTCFullYear();
  let m = d.getUTCMonth() + 1;
  const out: number[] = [];
  for (let guard = 0; guard < 400; guard += 1) {
    if (m > 11) {
      y += Math.floor(m / 12);
      m %= 12;
    }
    const t = Date.UTC(y, m, 1);
    if (t > hi) break;
    if (m % every === 0 && t >= lo) out.push(t);
    m += 1;
  }
  return out;
}

// ---- options ----

export function obj(v: unknown): Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

/** Line pattern: solid, dashed or dotted (distinguishes series without relying on colour). */
export type Dash = "solid" | "dashed" | "dotted";

export interface SeriesOpt {
  readonly column: string;
  readonly label: string;
  readonly color?: string;
  readonly fill?: boolean;
  readonly dash?: Dash;
  /** Legend text shown when nothing is hovered (e.g. "median +4.1%"). */
  readonly note?: string;
}

export function dashOf(o: { readonly dash?: Dash }): Dash {
  return o.dash ?? "solid";
}

/** Canvas `setLineDash` pattern for a dash style. */
export function dashPattern(d: Dash): number[] {
  return d === "dashed" ? [5, 4] : d === "dotted" ? [1.5, 3] : [];
}

/** `series` option entries (invalid entries skipped). */
export function seriesOpts(v: unknown): SeriesOpt[] {
  if (!Array.isArray(v)) return [];
  const out: SeriesOpt[] = [];
  for (const raw of v) {
    const o = obj(raw);
    if (typeof o["column"] !== "string") continue;
    const dash = o["dash"] === "dashed" || o["dash"] === "dotted" || o["dash"] === "solid" ? o["dash"] : undefined;
    out.push({
      column: o["column"],
      label: typeof o["label"] === "string" ? o["label"] : o["column"],
      ...(typeof o["color"] === "string" ? { color: o["color"] } : {}),
      ...(o["fill"] === true ? { fill: true } : {}),
      ...(dash !== undefined ? { dash } : {}),
      ...(typeof o["note"] === "string" ? { note: o["note"] } : {}),
    });
  }
  return out;
}

// ---- legend ----

export interface LegendItem {
  readonly label: string;
  readonly token: `--${string}`;
  readonly dash?: Dash;
  /** Swatch shape: line (default for lines) or a filled block (bars, areas). */
  readonly shape?: "line" | "block";
  /** Value shown after the label (last / hovered value, or a note). */
  readonly value?: string;
}

/** Legend row; each item carries a value span (`.sq-chart__legend-value`, empty → hidden). */
export function legendEl(items: readonly LegendItem[]): HTMLElement {
  const row = el("div", "sq-chart__legend");
  for (const it of items) {
    const item = el("span", "sq-chart__legend-item");
    const dash = dashOf(it);
    const sw = el("span", `sq-chart__swatch sq-chart__swatch--${it.shape ?? "line"}${dash === "dashed" ? " is-dashed" : dash === "dotted" ? " is-dotted" : ""}`);
    sw.style.setProperty("--sq-swatch", `var(${it.token})`);
    item.append(sw, el("span", "sq-chart__legend-label", it.label), el("span", "sq-chart__legend-value", it.value ?? ""));
    row.append(item);
  }
  return row;
}

// ---- motion ----

/** True when the user asked for reduced motion (no transitions then). */
export function motionReduced(): boolean {
  try {
    return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/**
 * A 240 ms fade (token `--dur`, easing `--ease`) on a freshly painted surface: the only data-update
 * transition the design system allows (nothing moves). Skipped under reduced motion or without the
 * Web Animations API. Returns a cancel function.
 */
export function fadeIn(target: HTMLElement): () => void {
  if (motionReduced() || typeof target.animate !== "function") return () => undefined;
  const ms = Number.parseFloat(readToken("--dur")) || 240;
  const anim = target.animate([{ opacity: 0.25 }, { opacity: 1 }], { duration: ms, easing: readToken("--ease") || "ease-out" });
  return () => anim.cancel();
}

// ---- canvas labels ----

/**
 * A small value tag (filled `--radius` box, 10px tabular text), e.g. a last-value tag on the y axis
 * or the label of the selected bar. `align` positions the box relative to (x, y).
 */
export function valueTag(
  ctx: CanvasRenderingContext2D,
  text: string,
  x: number,
  y: number,
  o: { readonly bg: `--${string}`; readonly fg: `--${string}`; readonly align?: "left" | "right" | "center"; readonly border?: `--${string}` },
): { x: number; y: number; w: number; h: number } {
  ctx.save();
  ctx.font = font("--fs-micro", 500);
  const w = Math.ceil(ctx.measureText(text).width) + 8;
  const h = 14;
  const bx = Math.round(o.align === "right" ? x - w : o.align === "center" ? x - w / 2 : x);
  const by = Math.round(y - h / 2);
  const r = Number.parseFloat(readToken("--radius")) || 2;
  ctx.beginPath();
  if (typeof ctx.roundRect === "function") ctx.roundRect(bx, by, w, h, r);
  else ctx.rect(bx, by, w, h);
  ctx.fillStyle = readToken(o.bg);
  ctx.fill();
  if (o.border !== undefined) {
    ctx.strokeStyle = readToken(o.border);
    ctx.lineWidth = 1;
    ctx.stroke();
  }
  ctx.fillStyle = readToken(o.fg);
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(text, bx + w / 2, by + h / 2 + 0.5);
  ctx.restore();
  return { x: bx, y: by, w, h };
}

/** Spreads label centres (sorted ascending) so neighbours are at least `gap` apart, within [lo, hi]. */
export function spread(ys: readonly number[], gap: number, lo: number, hi: number): number[] {
  const order = ys.map((y, i) => ({ y, i })).sort((a, b) => a.y - b.y);
  const out = order.map((o) => Math.max(lo, Math.min(hi, o.y)));
  for (let k = 1; k < out.length; k += 1) out[k] = Math.max(out[k] ?? 0, (out[k - 1] ?? 0) + gap);
  for (let k = out.length - 1; k >= 0; k -= 1) {
    if ((out[k] ?? 0) > hi - (out.length - 1 - k) * gap) out[k] = hi - (out.length - 1 - k) * gap;
    if (k < out.length - 1) out[k] = Math.min(out[k] ?? 0, (out[k + 1] ?? 0) - gap);
  }
  const res = new Array<number>(ys.length);
  order.forEach((o, k) => (res[o.i] = out[k] ?? o.y));
  return res;
}

/** Axis title (11px uppercase, faint), e.g. the unit of a value axis. */
export function axisTitle(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, align: CanvasTextAlign = "left", baseline: CanvasTextBaseline = "top"): void {
  if (text === "") return;
  ctx.save();
  ctx.font = font("--fs-micro", 500);
  ctx.fillStyle = readToken("--text-faint");
  ctx.textAlign = align;
  ctx.textBaseline = baseline;
  ctx.fillText(text.toUpperCase(), x, y);
  ctx.restore();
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
  /**
   * Legend values while item `active` is hovered/focused (-1 = resting state, e.g. last values or
   * notes); one entry per legend item. Absent = the legend shows no values.
   */
  legend?(active: number): readonly string[];
  /** True when there is nothing to plot: the chart shows an empty-state Statement, no axes. */
  empty?(): boolean;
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

export interface CanvasChartOptions {
  readonly kind: string;
  /** Kind label for the accessible name, e.g. "Bar chart". */
  readonly label: string;
  readonly onSelect?: ((key: string) => void) | undefined;
  /** Current Arrow buffer (enables "Open as table" together with `table`). */
  readonly data?: () => ArrayBuffer;
  readonly table?: OutputRenderer;
}

export function mountCanvasChart(container: HTMLElement, opts: CanvasChartOptions, model: PlotModel, legend: readonly LegendItem[]): CanvasChart {
  const d = new Disposer();
  live += 1;
  d.add(() => (live -= 1));
  const root = el("div", `sq-chart sq-chart--${opts.kind}`);
  const legendHost = el("div", "sq-chart__legend-host");
  const plot = el("div", "sq-chart__plot");
  const canvas = el("canvas", "sq-chart__canvas");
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
  if (selectable) canvas.classList.add("is-selectable");

  const size = (): Size => ({ w: plot.clientWidth, h: plot.clientHeight });

  // Nothing to plot: an empty-state Statement instead of an axis frame (no draw calls).
  let emptyState: { readonly el: HTMLElement; destroy(): void } | undefined;
  let isEmpty = false;
  const syncEmpty = (): void => {
    isEmpty = current.count() === 0 || current.empty?.() === true;
    canvas.hidden = isEmpty;
    if (isEmpty && emptyState === undefined) {
      emptyState = Statement({ lead: "No data.", rest: "Nothing to plot for this run.", size: "sm" });
      emptyState.el.classList.add("sq-chart__empty");
      plot.append(emptyState.el);
    } else if (!isEmpty && emptyState !== undefined) {
      emptyState.destroy();
      emptyState = undefined;
    }
  };
  d.add(() => emptyState?.destroy());

  const paint = (): void => {
    if (isEmpty) return;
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

  // One focus stop named by the output title + subtitle, a polite live region, "Open as table".
  const a11y = chartA11y(container, root, canvas, {
    kindLabel: opts.label,
    chartParts: [legendHost, plot],
    ...(opts.data !== undefined && opts.table !== undefined ? { data: opts.data, table: opts.table } : {}),
    onChartShown: () => {
      cancelFrame();
      paint();
    },
  });
  d.add(() => a11y.dispose());

  // Tooltip: the kit tooltip is anchored to a 1px element moved to the active item. A keyboard
  // tooltip yields to the pointer: a hover inside the chart replaces it, any pointer movement
  // outside the chart hides it, and blur hides it.
  d.add(attachTooltip(tipAnchor, () => tipText, { delayMs: 60 }));
  let keyboardTip = false;
  const onForeignPointer = (ev: Event): void => {
    if (ev.target !== canvas) showTip(-1);
  };
  const watchPointer = (on: boolean): void => {
    if (on === keyboardTip) return;
    keyboardTip = on;
    if (on) document.addEventListener("mousemove", onForeignPointer, true);
    else document.removeEventListener("mousemove", onForeignPointer, true);
  };
  const showTip = (i: number, viaKeyboard = false): void => {
    tipAnchor.dispatchEvent(new Event("mouseleave"));
    watchPointer(false);
    if (i < 0 || i >= current.count()) {
      tipText = "";
      return;
    }
    tipText = current.tip(i);
    const a = current.anchor(i);
    tipAnchor.style.setProperty("left", `${Math.round(a.x)}px`);
    tipAnchor.style.setProperty("top", `${Math.round(a.y)}px`);
    tipAnchor.dispatchEvent(new Event("mouseenter"));
    if (viaKeyboard) watchPointer(true);
  };
  d.add(() => watchPointer(false));

  // Legend values follow the hovered / focused item (resting values otherwise).
  let legendValues: HTMLElement[] = [];
  const syncLegend = (): void => {
    if (legendValues.length === 0 || current.legend === undefined) return;
    const active = hover >= 0 ? hover : focused ? focus : -1;
    const vals = current.legend(active);
    legendValues.forEach((node, k) => {
      const t = vals[k] ?? "";
      if (node.textContent !== t) node.textContent = t;
    });
  };

  const setHover = (i: number): void => {
    if (i === hover) return;
    hover = i;
    canvas.classList.toggle("is-pointing", selectable && i >= 0 && current.key(i) !== undefined);
    showTip(i);
    syncLegend();
    request();
  };

  const local = (ev: MouseEvent): { x: number; y: number } => {
    const r = canvas.getBoundingClientRect();
    return { x: ev.clientX - r.left, y: ev.clientY - r.top };
  };
  d.on<MouseEvent>(canvas, "mousemove", (ev) => {
    const p = local(ev);
    const i = current.hit(p.x, p.y);
    // The pointer takes over from a keyboard tooltip even over empty plot space.
    if (keyboardTip && i < 0) showTip(-1);
    setHover(i);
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
  const focusPoint = (i: number): void => {
    focus = i;
    showTip(focus, true);
    a11y.announce(focus >= 0 && focus < current.count() ? current.tip(focus) : "");
    syncLegend();
    request();
  };
  d.on(canvas, "focus", () => {
    focused = true;
    if (focus < 0 && current.count() > 0) focus = 0;
    // Keyboard users get the same tooltip (and an announcement) for the focused item.
    if (hover < 0) focusPoint(focus);
    else {
      syncLegend();
      request();
    }
  });
  d.on(canvas, "blur", () => {
    focused = false;
    showTip(-1);
    syncLegend();
    request();
  });
  d.on<KeyboardEvent>(canvas, "keydown", (ev) => {
    if (a11y.isTableKey(ev)) {
      ev.preventDefault();
      showTip(-1);
      a11y.toggleTable();
      return;
    }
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
    focusPoint(next);
  });

  // Resize repaints synchronously (observer callbacks run after layout, before paint), so a frame
  // never shows a canvas sized for a previous layout.
  const ro =
    typeof ResizeObserver === "function"
      ? new ResizeObserver(() => {
          if (!visible || a11y.tableOpen) return;
          cancelFrame();
          paint();
        })
      : undefined;
  ro?.observe(plot);
  d.add(() => ro?.disconnect());
  d.add(cancelFrame);

  const setLegend = (items: readonly LegendItem[]): void => {
    legendHost.replaceChildren();
    legendValues = [];
    if (items.length >= 2 || (items.length === 1 && current.legend !== undefined)) {
      const row = legendEl(items);
      legendValues = [...row.querySelectorAll<HTMLElement>(".sq-chart__legend-value")];
      legendHost.append(row);
      syncLegend();
    }
  };
  syncEmpty();
  setLegend(legend);
  paint();
  let cancelFade = fadeIn(canvas);
  d.add(() => cancelFade());

  return {
    root,
    setModel(m, items) {
      current = m;
      if (hover >= m.count()) hover = -1;
      if (focus >= m.count()) focus = -1;
      syncEmpty();
      setLegend(items);
      if (visible && !a11y.tableOpen) {
        cancelFrame();
        paint();
        cancelFade();
        cancelFade = fadeIn(canvas);
      }
    },
    setVisible(v) {
      if (v === visible) return;
      visible = v;
      root.hidden = !v;
      a11y.setVisible(v);
      if (!v) {
        cancelFrame();
        ro?.unobserve(plot);
        setHover(-1);
        showTip(-1);
        return;
      }
      ro?.observe(plot);
      if (!a11y.tableOpen) paint();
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
