// Launchpad geometry (SPEC-0020 §4.5, Amendment A1). PersonalBB P-25 (semantics)
// Pure integer-px functions in canvas coordinates at zoom 1. No DOM, no telemetry, no storage.
// Deliberate difference from the earlier project: the magnet wins over the 8px grid on any axis it
// catches, so GUTTER_PX gaps survive the single "Snap 8px" toggle.

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CanvasSize {
  width: number;
  height: number;
}

export type DockZone = "left" | "right" | "top" | "bottom" | "top-left" | "top-right" | "bottom-left" | "bottom-right" | "fill";
export type ResizeHandle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
export type Side = "n" | "s" | "e" | "w";

export const GRID_PX = 8;
export const GUTTER_PX = 4;
export const MIN_PANEL: Readonly<{ w: number; h: number }> = { w: 200, h: 120 };

export const MAGNET_PX = 8;
export const DOCK_EDGE_PX = 24;
export const PLACE_STEP_PX = 32;
export const CASCADE_STEP_PX = 24;
export const MIN_SHOWN_PX = 24;
export const MAX_COORD_PX = 16_384;
/** Height taken by the fixed chrome: titlebar 32 + toolbar 28 + status bar 20. */
export const CHROME_HEIGHT_PX = 80;

export const MIN_CANVAS: Readonly<CanvasSize> = { width: MIN_PANEL.w + 2 * GUTTER_PX, height: MIN_PANEL.h + 2 * GUTTER_PX };
export const DEFAULT_CANVAS: Readonly<CanvasSize> = { width: 1920, height: 1000 };

const G = GUTTER_PX;

/** clamp(v, a, b) = min(max(v, a), max(a, b)): an inverted range collapses to `a`. */
export function clamp(v: number, a: number, b: number): number {
  return Math.min(Math.max(v, a), Math.max(a, b));
}

export function gridLine(v: number): number {
  return G + Math.round((v - G) / GRID_PX) * GRID_PX;
}

export function clampMove(r: Rect, c: CanvasSize): Rect {
  return { x: clamp(r.x, 0, c.width - r.w), y: clamp(r.y, 0, c.height - r.h), w: r.w, h: r.h };
}

function round(r: Rect): Rect {
  return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.w), h: Math.round(r.h) };
}

/** Gap between [a0, a1) and [b0, b1) on one axis (0 when they overlap). */
function gap(a0: number, a1: number, b0: number, b1: number): number {
  return Math.max(0, b0 - a1, a0 - b1);
}

interface Lines {
  lead: number[];
  trail: number[];
}

/** Magnet lines for the x axis (axis "x") or the y axis (axis "y") of `r`. */
function magnetLines(r: Rect, others: readonly Rect[], c: CanvasSize, axis: "x" | "y", reach: number): Lines {
  const size = axis === "x" ? c.width : c.height;
  const lines: Lines = { lead: [G], trail: [size - G] };
  for (const o of others) {
    // The gap on the OTHER axis decides whether the panels are level.
    const cross = axis === "x" ? gap(r.y, r.y + r.h, o.y, o.y + o.h) : gap(r.x, r.x + r.w, o.x, o.x + o.w);
    const o0 = axis === "x" ? o.x : o.y;
    const o1 = axis === "x" ? o.x + o.w : o.y + o.h;
    if (cross <= reach) {
      lines.lead.push(o1 + G); // beside: touch with a gutter
      lines.trail.push(o0 - G);
    }
    if (cross <= 4 * reach) {
      lines.lead.push(o0); // near: edges align flush
      lines.trail.push(o1);
    }
  }
  return lines;
}

/** The line of `list` nearest to `v` within `reach` (earlier line wins a tie), or undefined. */
function nearest(list: readonly number[], v: number, reach: number): { line: number; dist: number } | undefined {
  let best: { line: number; dist: number } | undefined;
  for (const line of list) {
    const dist = Math.abs(line - v);
    if (dist <= reach && (best === undefined || dist < best.dist)) {
      best = { line, dist };
    }
  }
  return best;
}

function magnetAxis(pos: number, size: number, lines: Lines, reach: number): { pos: number; caught: boolean } {
  const s = nearest(lines.lead, pos, reach);
  const e = nearest(lines.trail, pos + size, reach);
  if (s === undefined && e === undefined) {
    return { pos, caught: false };
  }
  if (s !== undefined && (e === undefined || s.dist <= e.dist)) {
    return { pos: s.line, caught: true };
  }
  return { pos: (e as { line: number }).line - size, caught: true };
}

export function magnetMove(r: Rect, others: readonly Rect[], c: CanvasSize, reach: number = MAGNET_PX): { rect: Rect; caughtX: boolean; caughtY: boolean } {
  const x = magnetAxis(r.x, r.w, magnetLines(r, others, c, "x", reach), reach);
  const y = magnetAxis(r.y, r.h, magnetLines(r, others, c, "y", reach), reach);
  return { rect: { x: x.pos, y: y.pos, w: r.w, h: r.h }, caughtX: x.caught, caughtY: y.caught };
}

export function snapMove(raw: Rect, others: readonly Rect[], c: CanvasSize, snap: boolean): Rect {
  const b = round(clampMove(raw, c));
  if (!snap) {
    return b;
  }
  const m = magnetMove(b, others, c, MAGNET_PX);
  const x = m.caughtX ? m.rect.x : gridLine(b.x);
  const y = m.caughtY ? m.rect.y : gridLine(b.y);
  return clampMove({ x, y, w: b.w, h: b.h }, c);
}

function sidesOf(handle: ResizeHandle): Set<Side> {
  return new Set(handle.split("") as Side[]);
}

export function resizeRect(start: Rect, handle: ResizeHandle, dx: number, dy: number, c: CanvasSize): Rect {
  const sides = sidesOf(handle);
  let { x, y, w, h } = start;
  if (sides.has("e")) {
    w = clamp(start.w + dx, MIN_PANEL.w, c.width - start.x);
  }
  if (sides.has("s")) {
    h = clamp(start.h + dy, MIN_PANEL.h, c.height - start.y);
  }
  if (sides.has("w")) {
    x = clamp(start.x + dx, 0, start.x + start.w - MIN_PANEL.w);
    w = start.x + start.w - x;
  }
  if (sides.has("n")) {
    y = clamp(start.y + dy, 0, start.y + start.h - MIN_PANEL.h);
    h = start.y + start.h - y;
  }
  return round({ x, y, w, h });
}

export function magnetResize(
  r: Rect,
  handle: ResizeHandle,
  others: readonly Rect[],
  c: CanvasSize,
  reach: number = MAGNET_PX,
): { rect: Rect; caught: ReadonlySet<Side> } {
  const sides = sidesOf(handle);
  const caught = new Set<Side>();
  const out = { ...r };
  const lx = magnetLines(r, others, c, "x", reach);
  const ly = magnetLines(r, others, c, "y", reach);
  if (sides.has("e")) {
    const e = nearest(lx.trail, r.x + r.w, reach);
    if (e !== undefined && e.line - out.x >= MIN_PANEL.w) {
      out.w = e.line - out.x;
      caught.add("e");
    }
  }
  if (sides.has("w")) {
    const s = nearest(lx.lead, r.x, reach);
    const right = r.x + r.w;
    if (s !== undefined && right - s.line >= MIN_PANEL.w) {
      out.x = s.line;
      out.w = right - s.line;
      caught.add("w");
    }
  }
  if (sides.has("s")) {
    const e = nearest(ly.trail, r.y + r.h, reach);
    if (e !== undefined && e.line - out.y >= MIN_PANEL.h) {
      out.h = e.line - out.y;
      caught.add("s");
    }
  }
  if (sides.has("n")) {
    const s = nearest(ly.lead, r.y, reach);
    const bottom = r.y + r.h;
    if (s !== undefined && bottom - s.line >= MIN_PANEL.h) {
      out.y = s.line;
      out.h = bottom - s.line;
      caught.add("n");
    }
  }
  return { rect: out, caught };
}

export function snapResize(
  start: Rect,
  handle: ResizeHandle,
  dx: number,
  dy: number,
  others: readonly Rect[],
  c: CanvasSize,
  snap: boolean,
): Rect {
  const r = resizeRect(start, handle, dx, dy, c);
  if (!snap) {
    return r;
  }
  const m = magnetResize(r, handle, others, c);
  const out = { ...m.rect };
  const sides = sidesOf(handle);
  if (sides.has("e") && !m.caught.has("e")) {
    const right = gridLine(out.x + out.w);
    if (right - out.x >= MIN_PANEL.w && right <= c.width) out.w = right - out.x;
  }
  if (sides.has("w") && !m.caught.has("w")) {
    const right = out.x + out.w;
    const left = gridLine(out.x);
    if (right - left >= MIN_PANEL.w && left >= 0) {
      out.x = left;
      out.w = right - left;
    }
  }
  if (sides.has("s") && !m.caught.has("s")) {
    const bottom = gridLine(out.y + out.h);
    if (bottom - out.y >= MIN_PANEL.h && bottom <= c.height) out.h = bottom - out.y;
  }
  if (sides.has("n") && !m.caught.has("n")) {
    const bottom = out.y + out.h;
    const top = gridLine(out.y);
    if (bottom - top >= MIN_PANEL.h && top >= 0) {
      out.y = top;
      out.h = bottom - top;
    }
  }
  return out;
}

/** Fractions 0..1 of the canvas to a px rect with GUTTER_PX gaps. */
export function tileRect(f: { x0: number; x1: number; y0: number; y1: number }, c: CanvasSize): Rect {
  const lead = (v: number, len: number): number => G + Math.round((len - 2 * G) * v) + (v > 0 ? G / 2 : 0);
  const trail = (v: number, len: number): number => G + Math.round((len - 2 * G) * v) - (v < 1 ? G / 2 : 0);
  const x = lead(f.x0, c.width);
  const y = lead(f.y0, c.height);
  return { x, y, w: trail(f.x1, c.width) - x, h: trail(f.y1, c.height) - y };
}

const DOCK_FRACTIONS: Readonly<Record<DockZone, { x0: number; x1: number; y0: number; y1: number }>> = {
  left: { x0: 0, x1: 0.5, y0: 0, y1: 1 },
  right: { x0: 0.5, x1: 1, y0: 0, y1: 1 },
  top: { x0: 0, x1: 1, y0: 0, y1: 0.5 },
  bottom: { x0: 0, x1: 1, y0: 0.5, y1: 1 },
  "top-left": { x0: 0, x1: 0.5, y0: 0, y1: 0.5 },
  "top-right": { x0: 0.5, x1: 1, y0: 0, y1: 0.5 },
  "bottom-left": { x0: 0, x1: 0.5, y0: 0.5, y1: 1 },
  "bottom-right": { x0: 0.5, x1: 1, y0: 0.5, y1: 1 },
  fill: { x0: 0, x1: 1, y0: 0, y1: 1 },
};

export const DOCK_ZONES = Object.keys(DOCK_FRACTIONS) as DockZone[];

export function dockRect(zone: DockZone, c: CanvasSize): Rect {
  return tileRect(DOCK_FRACTIONS[zone], c);
}

/** Dock zone under the pointer (canvas px; may lie outside the canvas), or null. */
export function dockZoneAt(px: number, py: number, c: CanvasSize): DockZone | null {
  const W = c.width;
  const H = c.height;
  const l = px <= DOCK_EDGE_PX;
  const r = px >= W - DOCK_EDGE_PX;
  const t = py <= DOCK_EDGE_PX;
  const b = py >= H - DOCK_EDGE_PX;
  if (!l && !r && !t && !b) {
    return null;
  }
  const cx = Math.max(56, Math.round(0.12 * W));
  const cy = Math.max(56, Math.round(0.15 * H));
  if ((l && py <= cy) || (t && px <= cx)) return "top-left";
  if ((r && py <= cy) || (t && px >= W - cx)) return "top-right";
  if ((l && py >= H - cy) || (b && px <= cx)) return "bottom-left";
  if ((r && py >= H - cy) || (b && px >= W - cx)) return "bottom-right";
  if (py < 0) return "fill";
  if (l) return "left";
  if (r) return "right";
  if (t) return "top";
  return "bottom";
}

const floor8 = (v: number): number => Math.floor(v / 8) * 8;
const round8 = (v: number): number => Math.round(v / 8) * 8;

export function defaultPanelSize(c: CanvasSize): { w: number; h: number } {
  return {
    w: Math.max(MIN_PANEL.w, floor8((c.width - 4 * G) / 3)),
    h: Math.max(MIN_PANEL.h, floor8((c.height - 3 * G) / 2)),
  };
}

function intersection(a: Rect, b: Rect): number {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? w * h : 0;
}

/** Σ area(r ∩ inflate(o, GUTTER_PX)) over the other panels. */
export function coverage(r: Rect, others: readonly Rect[]): number {
  let sum = 0;
  for (const o of others) {
    sum += intersection(r, { x: o.x - G, y: o.y - G, w: o.w + 2 * G, h: o.h + 2 * G });
  }
  return sum;
}

function candidates(step: number, limit: number, extra: readonly number[]): number[] {
  const set = new Set<number>([G]);
  for (let v = G + step; v <= limit; v += step) set.add(v);
  for (const v of extra) set.add(v);
  return [...set].filter((v) => v <= limit).sort((a, b) => a - b);
}

/** First fit (least coverage) for a new panel; cascades from `anchor` when the page is crowded. */
export function placeRect(others: readonly Rect[], c: CanvasSize, anchor?: Rect): Rect {
  const { w, h } = defaultPanelSize(c);
  if (others.length === 0) {
    return { x: G, y: G, w, h };
  }
  const xs = candidates(PLACE_STEP_PX, c.width - G - w, others.map((o) => o.x + o.w + G)).filter((x) => x >= 0);
  const ys = candidates(PLACE_STEP_PX, c.height - G - h, others.map((o) => o.y + o.h + G)).filter((y) => y >= 0);
  let best: Rect | undefined;
  let bestCov = Number.POSITIVE_INFINITY;
  for (const y of ys) {
    for (const x of xs) {
      const r = { x, y, w, h };
      const cov = coverage(r, others);
      if (cov < bestCov) {
        bestCov = cov;
        best = r;
        if (cov === 0) break;
      }
    }
    if (bestCov === 0) break;
  }
  if (best !== undefined && bestCov <= 0.3 * w * h) {
    return best;
  }
  if (anchor !== undefined) {
    const x = anchor.x + CASCADE_STEP_PX;
    const y = anchor.y + CASCADE_STEP_PX;
    if (x + w <= c.width - G && y + h <= c.height - G) {
      return { x, y, w, h };
    }
  }
  return { x: G, y: G, w, h };
}

export function cascadeRects(n: number, c: CanvasSize): Rect[] {
  const w = Math.min(c.width - 2 * G, Math.max(520, round8(0.55 * c.width)));
  const h = Math.min(c.height - 2 * G, Math.max(340, round8(0.6 * c.height)));
  const out: Rect[] = [];
  let x = G;
  let y = G;
  for (let i = 0; i < n; i += 1) {
    if (x + w > c.width - G || y + h > c.height - G) {
      x = G;
      y = G;
    }
    out.push({ x, y, w, h });
    x += CASCADE_STEP_PX;
    y += CASCADE_STEP_PX;
  }
  return out;
}

const finite = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

/** Rounds, enforces MIN_PANEL / MAX_COORD_PX and clamps into reachable coordinates. Never re-snaps. */
export function normalizeRect(r: Rect): Rect | null {
  if (!finite(r.x) || !finite(r.y) || !finite(r.w) || !finite(r.h)) {
    return null;
  }
  const w = clamp(Math.round(r.w), MIN_PANEL.w, MAX_COORD_PX);
  const h = clamp(Math.round(r.h), MIN_PANEL.h, MAX_COORD_PX);
  return { x: clamp(Math.round(r.x), 0, MAX_COORD_PX - w), y: clamp(Math.round(r.y), 0, MAX_COORD_PX - h), w, h };
}

/** Validates a persisted or demo rect (§4.5 rule 15); null when it is corrupt or unreachable. */
export function sanitizeRect(raw: unknown): Rect | null {
  if (typeof raw !== "object" || raw === null) {
    return null;
  }
  const o = raw as Record<string, unknown>;
  const { x, y, w, h } = o;
  if (!finite(x) || !finite(y) || !finite(w) || !finite(h)) {
    return null;
  }
  const r = { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) };
  if (r.w < MIN_SHOWN_PX || r.h < MIN_SHOWN_PX) return null;
  if (r.x + r.w < MIN_SHOWN_PX || r.y + r.h < MIN_SHOWN_PX) return null;
  if (r.x > MAX_COORD_PX - MIN_SHOWN_PX || r.y > MAX_COORD_PX - MIN_SHOWN_PX) return null;
  const ww = clamp(r.w, MIN_PANEL.w, MAX_COORD_PX);
  const hh = clamp(r.h, MIN_PANEL.h, MAX_COORD_PX);
  return { x: clamp(r.x, 0, MAX_COORD_PX - ww), y: clamp(r.y, 0, MAX_COORD_PX - hh), w: ww, h: hh };
}

export function repairRects(
  list: readonly unknown[],
  fallback: (index: number, accepted: readonly Rect[]) => Rect,
): { rects: Rect[]; repaired: number[] } {
  const rects: Rect[] = [];
  const repaired: number[] = [];
  list.forEach((raw, i) => {
    const ok = sanitizeRect(raw);
    if (ok !== null) {
      rects.push(ok);
    } else {
      const fb = fallback(i, rects.slice());
      rects.push({ x: fb.x, y: fb.y, w: fb.w, h: fb.h });
      repaired.push(i);
    }
  });
  return { rects, repaired };
}

function usable(s: CanvasSize | undefined): s is CanvasSize {
  return (
    s !== undefined &&
    Number.isFinite(s.width) &&
    Number.isFinite(s.height) &&
    s.width >= MIN_CANVAS.width &&
    s.height >= MIN_CANVAS.height
  );
}

export function isUsableCanvas(s: CanvasSize | undefined): boolean {
  return usable(s);
}

export function usableCanvas(measured: CanvasSize, windowSize?: CanvasSize): { size: CanvasSize; measured: boolean } {
  if (usable(measured)) {
    return { size: { width: measured.width, height: measured.height }, measured: true };
  }
  const fromWindow = windowSize === undefined ? undefined : { width: windowSize.width, height: windowSize.height - CHROME_HEIGHT_PX };
  if (usable(fromWindow)) {
    return { size: fromWindow, measured: false };
  }
  return { size: { ...DEFAULT_CANVAS }, measured: false };
}

/** True when some rect overlaps `viewport` by at least MIN_SHOWN_PX on both axes. */
export function anyVisible(rects: readonly Rect[], viewport: Rect): boolean {
  return rects.some((r) => {
    const ox = Math.min(r.x + r.w, viewport.x + viewport.w) - Math.max(r.x, viewport.x);
    const oy = Math.min(r.y + r.h, viewport.y + viewport.h) - Math.max(r.y, viewport.y);
    return ox >= MIN_SHOWN_PX && oy >= MIN_SHOWN_PX;
  });
}
