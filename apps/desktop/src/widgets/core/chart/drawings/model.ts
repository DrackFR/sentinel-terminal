// Pure drawing model (SPEC-0008 §4.4.2). No DOM, no chart library.
// Geometry is anchored in time + price and projected through bar-index (logical) space;
// pixels only exist in the projection that the renderer and the hit-test share.
import type { Bars, ScopeClass } from "../core/types";
import type { Drawing, DrawingKind, DrawingStyle, Point } from "./types";

// ---------------------------------------------------------------------------------------------
// Kinds and point counts
// ---------------------------------------------------------------------------------------------

/** Every drawing kind, in toolbar order. */
export const DRAWING_KINDS: readonly DrawingKind[] = [
  "trend",
  "ray",
  "extended",
  "hline",
  "hray",
  "vline",
  "channel",
  "fib-retracement",
  "fib-extension",
  "rect",
  "ellipse",
  "triangle",
  "path",
  "text",
  "price-note",
  "measure",
];

export interface PointArity {
  readonly min: number;
  readonly max: number;
}

/** How many defining points a kind needs (path: 2..n, max = Infinity). */
export function pointArity(kind: DrawingKind): PointArity {
  switch (kind) {
    case "hline":
    case "hray":
    case "vline":
    case "text":
    case "price-note":
      return { min: 1, max: 1 };
    case "channel":
    case "fib-extension":
    case "triangle":
      return { min: 3, max: 3 };
    case "path":
      return { min: 2, max: Number.POSITIVE_INFINITY };
    case "trend":
    case "ray":
    case "extended":
    case "rect":
    case "ellipse":
    case "measure":
    case "fib-retracement":
      return { min: 2, max: 2 };
  }
}

export function isDrawingKind(value: unknown): value is DrawingKind {
  return typeof value === "string" && (DRAWING_KINDS as readonly string[]).includes(value);
}

export function isValidPointCount(kind: DrawingKind, n: number): boolean {
  const a = pointArity(kind);
  return Number.isInteger(n) && n >= a.min && n <= a.max;
}

export interface DrawingInit {
  readonly id: string;
  readonly kind: DrawingKind;
  readonly points: readonly Point[];
  readonly style: DrawingStyle;
  readonly text?: string;
  readonly locked?: boolean;
  readonly hidden?: boolean;
}

/** Builds a drawing; throws RangeError when the point count or a coordinate is invalid. */
export function createDrawing(init: DrawingInit): Drawing {
  if (!isValidPointCount(init.kind, init.points.length)) {
    throw new RangeError(`drawing kind ${init.kind} cannot have ${init.points.length} points`);
  }
  for (const pt of init.points) {
    if (!Number.isFinite(pt.t) || !Number.isFinite(pt.p)) {
      throw new RangeError("drawing points must be finite");
    }
  }
  const points = init.points.map((pt) => ({ t: pt.t, p: pt.p }));
  const base = {
    id: init.id,
    kind: init.kind,
    points,
    style: { color: init.style.color, width: init.style.width, dash: init.style.dash },
    locked: init.locked ?? false,
    hidden: init.hidden ?? false,
  };
  return init.text === undefined ? base : { ...base, text: init.text };
}

// ---------------------------------------------------------------------------------------------
// Bar-index (logical) space
// ---------------------------------------------------------------------------------------------

export interface BarIndex {
  /** Number of bars. */
  readonly n: number;
  /** Step s in seconds: (T[n-1] - T[0]) / (n-1) when n >= 2, else the nominal interval. */
  readonly step: number;
  /** The ascending bar times T (held by reference, not copied). */
  readonly times: Float64Array;
  /** Logical index of a time; null when there are no bars. */
  logicalOf(t: number): number | null;
  /** Inverse of logicalOf; null when there are no bars. */
  timeOf(l: number): number | null;
}

/** Last index lo with T[lo] <= t, for T[0] <= t < T[n-1]. */
function lastIndexAtOrBefore(times: Float64Array, t: number): number {
  let lo = 0;
  let hi = times.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >>> 1;
    if ((times[mid] as number) <= t) lo = mid;
    else hi = mid;
  }
  return lo;
}

/**
 * Bar-index space over ascending bar times (UTC epoch s). `nominalStep` is the interval in
 * seconds (see nominalStepSec) and is used only when fewer than two bars exist.
 */
export function createBarIndex(times: Float64Array, nominalStep: number): BarIndex {
  const n = times.length;
  const first = n > 0 ? (times[0] as number) : Number.NaN;
  const last = n > 0 ? (times[n - 1] as number) : Number.NaN;
  const step = n >= 2 ? (last - first) / (n - 1) : nominalStep;
  return {
    n,
    step,
    times,
    logicalOf(t: number): number | null {
      if (n === 0) return null;
      if (t <= first) return (t - first) / step;
      if (t >= last) return n - 1 + (t - last) / step;
      const lo = lastIndexAtOrBefore(times, t);
      const tLo = times[lo] as number;
      const tHi = times[lo + 1] as number;
      return lo + (t - tLo) / (tHi - tLo);
    },
    timeOf(l: number): number | null {
      if (n === 0) return null;
      if (l <= 0) return first + l * step;
      if (l >= n - 1) return last + (l - (n - 1)) * step;
      const i = Math.floor(l);
      const tI = times[i] as number;
      const tNext = times[i + 1] as number;
      return tI + (l - i) * (tNext - tI);
    },
  };
}

/** The bar time nearest to t (an integer logical slot; beyond the data it is an extrapolated slot). */
export function snapToBarTime(t: number, bi: BarIndex): number {
  const l = bi.logicalOf(t);
  if (l === null) return t;
  const snapped = bi.timeOf(Math.round(l));
  return snapped ?? t;
}

// ---------------------------------------------------------------------------------------------
// Edits (locked drawings are never moved, edited or removed)
// ---------------------------------------------------------------------------------------------

function shiftTime(t: number, dl: number, bi: BarIndex): number {
  const l = bi.logicalOf(t);
  if (l === null) return t;
  return bi.timeOf(l + dl) ?? t;
}

/**
 * Whole-shape move by Δlogical (bars) and Δprice: t' = timeOf(logicalOf(t) + Δl), p' = p + Δp.
 * hline / hray move only in price (t kept); vline moves only in time and snaps to the nearest bar
 * time (p kept). A locked drawing is returned unchanged (same object).
 */
export function moveDrawing(d: Drawing, delta: { readonly dl: number; readonly dp: number }, bi: BarIndex): Drawing {
  if (d.locked) return d;
  const { dl, dp } = delta;
  if (d.kind === "hline" || d.kind === "hray") {
    if (dp === 0) return d;
    return { ...d, points: d.points.map((pt) => ({ t: pt.t, p: pt.p + dp })) };
  }
  if (d.kind === "vline") {
    const points = d.points.map((pt) => ({ t: snapToBarTime(shiftTime(pt.t, dl, bi), bi), p: pt.p }));
    return samePoints(points, d.points) ? d : { ...d, points };
  }
  if (dl === 0 && dp === 0) return d;
  return { ...d, points: d.points.map((pt) => ({ t: shiftTime(pt.t, dl, bi), p: pt.p + dp })) };
}

function samePoints(a: readonly Point[], b: readonly Point[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const pa = a[i] as Point;
    const pb = b[i] as Point;
    if (pa.t !== pb.t || pa.p !== pb.p) return false;
  }
  return true;
}

/** Number of drag handles a drawing exposes (rectangle: 4; otherwise one per point). */
export function handleCount(d: Drawing): number {
  return d.kind === "rect" ? 4 : d.points.length;
}

/**
 * Drags handle `handle` to `to`. Handles 0..k-1 move one defining point. Rectangle handles 2 and 3
 * are the other corners: handle 2 → [(t_d, p_a), (t_b, p_d)], handle 3 → [(t_a, p_d), (t_d, p_b)].
 * hline keeps t (price only); vline keeps p and snaps t to the nearest bar time (needs `bi`).
 * A locked drawing or an unknown handle returns the drawing unchanged (same object).
 */
export function dragHandle(d: Drawing, handle: number, to: Point, bi?: BarIndex): Drawing {
  if (d.locked) return d;
  if (!Number.isInteger(handle) || handle < 0 || handle >= handleCount(d)) return d;
  if (!Number.isFinite(to.t) || !Number.isFinite(to.p)) return d;
  const pts = d.points;
  if (d.kind === "rect" && handle >= 2) {
    const a = pts[0] as Point;
    const b = pts[1] as Point;
    const points =
      handle === 2
        ? [
            { t: to.t, p: a.p },
            { t: b.t, p: to.p },
          ]
        : [
            { t: a.t, p: to.p },
            { t: to.t, p: b.p },
          ];
    return { ...d, points };
  }
  const old = pts[handle] as Point;
  let next: Point;
  if (d.kind === "hline") next = { t: old.t, p: to.p };
  else if (d.kind === "vline") next = { t: bi === undefined ? to.t : snapToBarTime(to.t, bi), p: old.p };
  else next = { t: to.t, p: to.p };
  if (next.t === old.t && next.p === old.p) return d;
  const points = pts.map((pt, i) => (i === handle ? next : pt));
  return { ...d, points };
}

export interface DrawingPatch {
  readonly style?: DrawingStyle;
  readonly text?: string;
}

/** Edits style and/or text; a locked drawing is returned unchanged (same object). */
export function editDrawing(d: Drawing, patch: DrawingPatch): Drawing {
  if (d.locked) return d;
  let next: Drawing = d;
  if (patch.style !== undefined) next = { ...next, style: { ...patch.style } };
  if (patch.text !== undefined) next = { ...next, text: patch.text };
  return next;
}

/** Locks or unlocks (always allowed: a locked drawing can be selected to unlock it). */
export function setLocked(d: Drawing, locked: boolean): Drawing {
  return d.locked === locked ? d : { ...d, locked };
}

export function setAllLocked(items: readonly Drawing[], locked: boolean): readonly Drawing[] {
  return items.map((d) => setLocked(d, locked));
}

/** Show / hide all drawings (a view toggle, allowed on locked drawings). */
export function setAllHidden(items: readonly Drawing[], hidden: boolean): readonly Drawing[] {
  return items.map((d) => (d.hidden === hidden ? d : { ...d, hidden }));
}

export interface RemoveResult {
  readonly items: readonly Drawing[];
  readonly removed: number;
  readonly lockedKept: number;
}

/** Removes the given ids except locked ones. */
export function removeDrawings(items: readonly Drawing[], ids: Iterable<string>): RemoveResult {
  const set = new Set(ids);
  const kept: Drawing[] = [];
  let removed = 0;
  let lockedKept = 0;
  for (const d of items) {
    if (!set.has(d.id)) kept.push(d);
    else if (d.locked) {
      kept.push(d);
      lockedKept++;
    } else removed++;
  }
  return { items: kept, removed, lockedKept };
}

/** "Remove all": skips locked drawings and reports how many stayed. */
export function removeAll(items: readonly Drawing[]): RemoveResult {
  return removeDrawings(
    items,
    items.map((d) => d.id),
  );
}

/** Statement after "Remove all"; null when nothing locked stayed. */
export function removeAllStatement(lockedKept: number): string | null {
  if (lockedKept <= 0) return null;
  return lockedKept === 1 ? "1 locked drawing was kept." : `${lockedKept} locked drawings were kept.`;
}

// ---------------------------------------------------------------------------------------------
// Magnet
// ---------------------------------------------------------------------------------------------

export type MagnetMode = "off" | "weak" | "strong";
/** `ohlc`: candles / bars / hollow / Heikin-Ashi; `line`: Line / Area / Baseline (the close only). */
export type MagnetSeriesKind = "ohlc" | "line";
export const MAGNET_WEAK_PX = 8;

export interface MagnetResult {
  readonly point: Point;
  readonly snapped: boolean;
  /** The bar looked at (round of the cursor's logical index), null when none exists. */
  readonly bar: number | null;
}

/**
 * Looks at bar i = round(logicalOf(cursor.t)); candidates are its non-NaN O/H/L/C (`line`: close);
 * the nearest in pixel y wins (ties: O, H, L, C order). Weak snaps only when |Δy| <= 8 px, Strong
 * always, Off never. A snapped point takes T[i] exactly.
 */
export function magnetSnap(
  cursor: Point,
  bi: BarIndex,
  bars: Bars,
  mode: MagnetMode,
  priceToY: (p: number) => number | null,
  seriesKind: MagnetSeriesKind,
): MagnetResult {
  const raw: MagnetResult = { point: cursor, snapped: false, bar: null };
  if (mode === "off") return raw;
  const l = bi.logicalOf(cursor.t);
  if (l === null || !Number.isFinite(l)) return raw;
  const i = Math.round(l);
  if (i < 0 || i >= bi.n || i >= bars.length) return raw;
  const cy = priceToY(cursor.p);
  if (cy === null || !Number.isFinite(cy)) return { ...raw, bar: i };
  const candidates: number[] =
    seriesKind === "line"
      ? [bars.close[i] as number]
      : [bars.open[i] as number, bars.high[i] as number, bars.low[i] as number, bars.close[i] as number];
  let best = Number.NaN;
  let bestDy = Number.POSITIVE_INFINITY;
  for (const v of candidates) {
    if (!Number.isFinite(v)) continue;
    const y = priceToY(v);
    if (y === null || !Number.isFinite(y)) continue;
    const dy = Math.abs(y - cy);
    if (dy < bestDy) {
      bestDy = dy;
      best = v;
    }
  }
  if (!Number.isFinite(best)) return { ...raw, bar: i };
  if (mode === "weak" && bestDy > MAGNET_WEAK_PX) return { ...raw, bar: i };
  return { point: { t: bi.times[i] as number, p: best }, snapped: true, bar: i };
}

// ---------------------------------------------------------------------------------------------
// Fibonacci
// ---------------------------------------------------------------------------------------------

export const FIB_RETRACEMENT_LEVELS: readonly number[] = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1];
export const FIB_EXTENSION_LEVELS: readonly number[] = [0, 0.618, 1, 1.618, 2.618];

export interface FibLevel {
  readonly level: number;
  readonly price: number;
  /** `(L·100).toFixed(1) + '%'`; the renderer appends the price in the series precision. */
  readonly label: string;
}

function fibLabel(level: number): string {
  return `${(level * 100).toFixed(1)}%`;
}

/** price(L) = p1 + (p0 − p1)·L: level 0 sits on the second point, level 1 on the first. */
export function fibRetracementLevels(p0: Point, p1: Point): readonly FibLevel[] {
  return FIB_RETRACEMENT_LEVELS.map((level) => ({
    level,
    price: p1.p + (p0.p - p1.p) * level,
    label: fibLabel(level),
  }));
}

/** Sentinel's extension: price(L) = p2 + (p1 − p0)·L. */
export function fibExtensionLevels(p0: Point, p1: Point, p2: Point): readonly FibLevel[] {
  return FIB_EXTENSION_LEVELS.map((level) => ({
    level,
    price: p2.p + (p1.p - p0.p) * level,
    label: fibLabel(level),
  }));
}

// ---------------------------------------------------------------------------------------------
// Measure
// ---------------------------------------------------------------------------------------------

export const MISSING_TEXT = "—";

export interface MeasureResult {
  /** p1 − p0. */
  readonly dPrice: number;
  /** (p1/p0 − 1)·100; null when p0 = 0 (or not finite). */
  readonly dPct: number | null;
  /** round(logicalOf(t1) − logicalOf(t0)); null without bars. */
  readonly bars: number | null;
  /** |t1 − t0| in seconds. */
  readonly dTime: number;
  readonly priceText: string;
  /** e.g. "21.00 %", or "—". */
  readonly pctText: string;
  /** e.g. "504 bars", or "—". */
  readonly barsText: string;
  /** Scope D: days with one decimal ("730.5 d"); scope I: "h:mm". */
  readonly timeText: string;
  /** priceText (pctText) · barsText · timeText */
  readonly text: string;
}

export function formatDuration(seconds: number, scope: ScopeClass): string {
  if (!Number.isFinite(seconds)) return MISSING_TEXT;
  if (scope === "D") return `${(seconds / 86_400).toFixed(1)} d`;
  const totalMin = Math.round(seconds / 60);
  const h = Math.floor(totalMin / 60);
  const m = totalMin - h * 60;
  return `${h}:${m < 10 ? "0" : ""}${m}`;
}

export function measure(a: Point, b: Point, bi: BarIndex | null, scope: ScopeClass, decimals = 2): MeasureResult {
  const dPrice = b.p - a.p;
  const dPct = a.p !== 0 && Number.isFinite(a.p) && Number.isFinite(b.p) ? (b.p / a.p - 1) * 100 : null;
  const l0 = bi === null ? null : bi.logicalOf(a.t);
  const l1 = bi === null ? null : bi.logicalOf(b.t);
  const bars = l0 === null || l1 === null ? null : Math.round(l1 - l0);
  const dTime = Math.abs(b.t - a.t);
  const priceText = Number.isFinite(dPrice) ? dPrice.toFixed(decimals) : MISSING_TEXT;
  const pctText = dPct === null ? MISSING_TEXT : `${dPct.toFixed(2)} %`;
  const barsText = bars === null ? MISSING_TEXT : `${bars} bars`;
  const timeText = formatDuration(dTime, scope);
  return {
    dPrice,
    dPct,
    bars,
    dTime,
    priceText,
    pctText,
    barsText,
    timeText,
    text: `${priceText} (${pctText}) · ${barsText} · ${timeText}`,
  };
}

// ---------------------------------------------------------------------------------------------
// Ray / extended-line clipping
// ---------------------------------------------------------------------------------------------

/**
 * Distance factor k from (x, y) along (dx, dy) to the edge of the w × h plot box:
 * k = min(tx, ty), clamped to >= 0, and 0 when not finite.
 */
export function toEdge(x: number, y: number, dx: number, dy: number, w: number, h: number): number {
  const tx = dx > 0 ? (w - x) / dx : dx < 0 ? -x / dx : Number.POSITIVE_INFINITY;
  const ty = dy > 0 ? (h - y) / dy : dy < 0 ? -y / dy : Number.POSITIVE_INFINITY;
  const k = Math.min(tx, ty);
  return Number.isFinite(k) ? Math.max(0, k) : 0;
}

// ---------------------------------------------------------------------------------------------
// Projection (shared by the renderer and the hit-test)
// ---------------------------------------------------------------------------------------------

export interface XY {
  readonly x: number;
  readonly y: number;
}

export interface Segment {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

export interface PlotBox {
  readonly w: number;
  readonly h: number;
}

export type ProjectedArea =
  /** Normalized: x0 <= x1, y0 <= y1. Hit: inside or within 6 px of the outline. */
  | { readonly type: "rect"; readonly x0: number; readonly y0: number; readonly x1: number; readonly y1: number }
  /** Hit: inside the ellipse with both radii grown by 6 px. */
  | { readonly type: "ellipse"; readonly cx: number; readonly cy: number; readonly rx: number; readonly ry: number }
  /** Hit: inside or within 6 px of an edge. */
  | { readonly type: "polygon"; readonly pts: readonly XY[] }
  /** Text bounding box; hit strictly inside it. */
  | { readonly type: "text"; readonly x: number; readonly y: number; readonly w: number; readonly h: number };

export interface FibLevelLine extends FibLevel {
  readonly y: number;
  readonly x0: number;
  readonly x1: number;
}

export interface ProjectedDrawing {
  readonly id: string;
  readonly kind: DrawingKind;
  /** Drag handles in handle order (rect: a, b, (x_a, y_b), (x_b, y_a)). */
  readonly handles: readonly XY[];
  /** Stroked line pieces, already clipped to the plot box (line-like hits use these). */
  readonly segments: readonly Segment[];
  /** Filled region for rect / ellipse / triangle / measure, or the text box. */
  readonly area: ProjectedArea | null;
  /** Fibonacci level lines (empty for other kinds). */
  readonly levels: readonly FibLevelLine[];
}

export interface TextBoxSize {
  readonly w: number;
  readonly h: number;
}

/** Fallback text box when the caller supplies no measurement: 7 px per character × 16 px. */
export function estimateTextBox(d: Drawing): TextBoxSize {
  const n = d.text === undefined || d.text.length === 0 ? 1 : d.text.length;
  return { w: n * 7, h: 16 };
}

function seg(a: XY, b: XY): Segment {
  return { x0: a.x, y0: a.y, x1: b.x, y1: b.y };
}

/**
 * Projects a drawing to pixels. `toX(t)` must go through logicalOf (logicalToCoordinate), `toY(p)`
 * through priceToCoordinate. Returns null when a coordinate the kind needs is unavailable.
 * Text and price notes: the box is anchored left-centre on the point (x .. x+w, y−h/2 .. y+h/2).
 */
export function projectDrawing(
  d: Drawing,
  toX: (t: number) => number | null,
  toY: (p: number) => number | null,
  plot: PlotBox,
  textSize?: (d: Drawing) => TextBoxSize,
): ProjectedDrawing | null {
  const { w, h } = plot;
  const base = { id: d.id, kind: d.kind };
  const xs: (number | null)[] = d.points.map((pt) => toX(pt.t));
  const ys: (number | null)[] = d.points.map((pt) => toY(pt.p));
  const all = (): XY[] | null => {
    const out: XY[] = [];
    for (let i = 0; i < xs.length; i++) {
      const x = xs[i];
      const y = ys[i];
      if (x === null || x === undefined || y === null || y === undefined) return null;
      if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
      out.push({ x, y });
    }
    return out;
  };
  const none = { area: null, levels: [] as readonly FibLevelLine[] };

  switch (d.kind) {
    case "hline": {
      const y = ys[0];
      if (y === null || y === undefined || !Number.isFinite(y)) return null;
      const x = xs[0];
      const handles = x === null || x === undefined || !Number.isFinite(x) ? [] : [{ x, y }];
      return { ...base, ...none, handles, segments: [{ x0: 0, y0: y, x1: w, y1: y }] };
    }
    case "vline": {
      const x = xs[0];
      if (x === null || x === undefined || !Number.isFinite(x)) return null;
      const y0 = ys[0];
      const hy = y0 === null || y0 === undefined || !Number.isFinite(y0) ? h / 2 : y0;
      return { ...base, ...none, handles: [{ x, y: hy }], segments: [{ x0: x, y0: 0, x1: x, y1: h }] };
    }
    default:
      break;
  }

  const p = all();
  if (p === null || p.length === 0) return null;
  const a = p[0] as XY;

  switch (d.kind) {
    case "hray": {
      const k = toEdge(a.x, a.y, 1, 0, w, h);
      return { ...base, ...none, handles: [a], segments: [{ x0: a.x, y0: a.y, x1: a.x + k, y1: a.y }] };
    }
    case "trend":
      return { ...base, ...none, handles: p, segments: [seg(a, p[1] as XY)] };
    case "ray": {
      const b = p[1] as XY;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const k = toEdge(a.x, a.y, dx, dy, w, h);
      const end = k > 0 ? { x: a.x + k * dx, y: a.y + k * dy } : b;
      return { ...base, ...none, handles: p, segments: [seg(a, end)] };
    }
    case "extended": {
      const b = p[1] as XY;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const kf = toEdge(a.x, a.y, dx, dy, w, h);
      const kb = toEdge(a.x, a.y, -dx, -dy, w, h);
      const end = kf > 0 ? { x: a.x + kf * dx, y: a.y + kf * dy } : b;
      const start = { x: a.x - kb * dx, y: a.y - kb * dy };
      return { ...base, ...none, handles: p, segments: [seg(start, end)] };
    }
    case "channel": {
      const b = p[1] as XY;
      const c = p[2] as XY;
      const yBase = b.x === a.x ? a.y : a.y + ((c.x - a.x) * (b.y - a.y)) / (b.x - a.x);
      const off = c.y - yBase;
      return {
        ...base,
        ...none,
        handles: p,
        segments: [seg(a, b), { x0: a.x, y0: a.y + off, x1: b.x, y1: b.y + off }],
      };
    }
    case "path": {
      const segments: Segment[] = [];
      for (let i = 1; i < p.length; i++) segments.push(seg(p[i - 1] as XY, p[i] as XY));
      return { ...base, ...none, handles: p, segments };
    }
    case "fib-retracement": {
      const b = p[1] as XY;
      const x0 = Math.min(a.x, b.x);
      const levels: FibLevelLine[] = [];
      for (const lv of fibRetracementLevels(d.points[0] as Point, d.points[1] as Point)) {
        const y = toY(lv.price);
        if (y === null || !Number.isFinite(y)) continue;
        levels.push({ ...lv, y, x0, x1: w });
      }
      const segments = [seg(a, b), ...levels.map((lv) => ({ x0: lv.x0, y0: lv.y, x1: lv.x1, y1: lv.y }))];
      return { ...base, handles: p, segments, area: null, levels };
    }
    case "fib-extension": {
      const b = p[1] as XY;
      const c = p[2] as XY;
      const levels: FibLevelLine[] = [];
      for (const lv of fibExtensionLevels(d.points[0] as Point, d.points[1] as Point, d.points[2] as Point)) {
        const y = toY(lv.price);
        if (y === null || !Number.isFinite(y)) continue;
        levels.push({ ...lv, y, x0: c.x, x1: w });
      }
      const segments = [seg(a, b), seg(b, c), ...levels.map((lv) => ({ x0: lv.x0, y0: lv.y, x1: lv.x1, y1: lv.y }))];
      return { ...base, handles: p, segments, area: null, levels };
    }
    case "rect":
    case "measure": {
      const b = p[1] as XY;
      const x0 = Math.min(a.x, b.x);
      const x1 = Math.max(a.x, b.x);
      const y0 = Math.min(a.y, b.y);
      const y1 = Math.max(a.y, b.y);
      const handles = d.kind === "rect" ? [a, b, { x: a.x, y: b.y }, { x: b.x, y: a.y }] : p;
      const segments: Segment[] = [
        { x0, y0, x1, y1: y0 },
        { x0: x1, y0, x1, y1 },
        { x0: x1, y0: y1, x1: x0, y1 },
        { x0, y0: y1, x1: x0, y1: y0 },
      ];
      return { ...base, handles, segments, area: { type: "rect", x0, y0, x1, y1 }, levels: [] };
    }
    case "ellipse": {
      const b = p[1] as XY;
      const area: ProjectedArea = {
        type: "ellipse",
        cx: (a.x + b.x) / 2,
        cy: (a.y + b.y) / 2,
        rx: Math.abs(b.x - a.x) / 2,
        ry: Math.abs(b.y - a.y) / 2,
      };
      return { ...base, handles: p, segments: [], area, levels: [] };
    }
    case "triangle": {
      const b = p[1] as XY;
      const c = p[2] as XY;
      return {
        ...base,
        handles: p,
        segments: [seg(a, b), seg(b, c), seg(c, a)],
        area: { type: "polygon", pts: p },
        levels: [],
      };
    }
    case "text":
    case "price-note": {
      const size = (textSize ?? estimateTextBox)(d);
      const area: ProjectedArea = { type: "text", x: a.x, y: a.y - size.h / 2, w: size.w, h: size.h };
      return { ...base, handles: [a], segments: [], area, levels: [] };
    }
  }
}

// ---------------------------------------------------------------------------------------------
// Hit-testing (pixel space)
// ---------------------------------------------------------------------------------------------

export const HIT_LINE_PX = 6;
export const HANDLE_RADIUS_PX = 5;

export interface HitResult {
  readonly id: string;
  /** Index of the drawing in the input array. */
  readonly index: number;
  readonly part: "handle" | "body";
  /** Handle index when part = 'handle', else null. */
  readonly handle: number | null;
}

function distSqToSegment(px: number, py: number, s: Segment): number {
  const dx = s.x1 - s.x0;
  const dy = s.y1 - s.y0;
  const len2 = dx * dx + dy * dy;
  let u = len2 > 0 ? ((px - s.x0) * dx + (py - s.y0) * dy) / len2 : 0;
  if (u < 0) u = 0;
  else if (u > 1) u = 1;
  const ex = s.x0 + u * dx - px;
  const ey = s.y0 + u * dy - py;
  return ex * ex + ey * ey;
}

function insidePolygon(px: number, py: number, pts: readonly XY[]): boolean {
  let inside = false;
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const a = pts[i] as XY;
    const b = pts[j] as XY;
    if (a.y > py !== b.y > py && px < ((b.x - a.x) * (py - a.y)) / (b.y - a.y) + a.x) inside = !inside;
  }
  return inside;
}

function hitArea(area: ProjectedArea, px: number, py: number): boolean {
  const tol = HIT_LINE_PX;
  switch (area.type) {
    case "rect": {
      const dx = Math.max(area.x0 - px, 0, px - area.x1);
      const dy = Math.max(area.y0 - py, 0, py - area.y1);
      return dx * dx + dy * dy <= tol * tol;
    }
    case "ellipse": {
      const rx = area.rx + tol;
      const ry = area.ry + tol;
      const nx = (px - area.cx) / rx;
      const ny = (py - area.cy) / ry;
      return nx * nx + ny * ny <= 1;
    }
    case "polygon": {
      if (insidePolygon(px, py, area.pts)) return true;
      const n = area.pts.length;
      for (let i = 0; i < n; i++) {
        const a = area.pts[i] as XY;
        const b = area.pts[(i + 1) % n] as XY;
        if (distSqToSegment(px, py, { x0: a.x, y0: a.y, x1: b.x, y1: b.y }) <= tol * tol) return true;
      }
      return false;
    }
    case "text":
      return px >= area.x && px <= area.x + area.w && py >= area.y && py <= area.y + area.h;
  }
}

function hitBody(pd: ProjectedDrawing, px: number, py: number): boolean {
  if (pd.area !== null && hitArea(pd.area, px, py)) return true;
  const tol2 = HIT_LINE_PX * HIT_LINE_PX;
  for (const s of pd.segments) if (distSqToSegment(px, py, s) <= tol2) return true;
  return false;
}

export interface HitTestOptions {
  /** When set, only this drawing's handles are considered (e.g. the selection). Default: all. */
  readonly handlesOf?: string;
}

/**
 * Pixel-space hit-test. `projected[i]` is projectDrawing(drawings[i]) (null = not drawable).
 * Hidden drawings are skipped. Handles (5 px radius) take precedence over bodies (6 px from a
 * line / outline); among drawings the topmost (last) wins; within one drawing the nearest handle.
 */
export function hitTest(
  drawings: readonly Drawing[],
  projected: readonly (ProjectedDrawing | null)[],
  px: number,
  py: number,
  opts?: HitTestOptions,
): HitResult | null {
  const r2 = HANDLE_RADIUS_PX * HANDLE_RADIUS_PX;
  const only = opts?.handlesOf;
  for (let i = drawings.length - 1; i >= 0; i--) {
    const d = drawings[i] as Drawing;
    const pd = projected[i];
    if (d.hidden || pd === null || pd === undefined) continue;
    if (only !== undefined && d.id !== only) continue;
    let best = -1;
    let bestD = Number.POSITIVE_INFINITY;
    for (let k = 0; k < pd.handles.length; k++) {
      const hnd = pd.handles[k] as XY;
      const dx = hnd.x - px;
      const dy = hnd.y - py;
      const dd = dx * dx + dy * dy;
      if (dd <= r2 && dd < bestD) {
        bestD = dd;
        best = k;
      }
    }
    if (best >= 0) return { id: d.id, index: i, part: "handle", handle: best };
  }
  for (let i = drawings.length - 1; i >= 0; i--) {
    const d = drawings[i] as Drawing;
    const pd = projected[i];
    if (d.hidden || pd === null || pd === undefined) continue;
    if (hitBody(pd, px, py)) return { id: d.id, index: i, part: "body", handle: null };
  }
  return null;
}
