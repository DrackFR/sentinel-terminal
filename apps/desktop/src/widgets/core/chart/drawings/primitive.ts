// Drawing series primitive and renderer (SPEC-0008 §4.4 "Implementation", §4.4.5).
// Every drawing is painted inside the chart canvas through the Lightweight Charts v5 plugin API, so
// `takeScreenshot()` includes it. Geometry comes from the pure model (projectDrawing); colours are
// stored token names resolved through chart/theme.ts (a null resolution draws nothing for that role).
//
// The object handed to `attachPrimitive` holds methods only (all state lives in closures), so recorders
// that walk call arguments never see stored token names.
import type {
  IPrimitivePaneRenderer,
  IPrimitivePaneView,
  ISeriesPrimitive,
  PrimitiveHoveredItem,
  SeriesAttachedParameter,
  Time,
} from "lightweight-charts";
import type { ScopeClass } from "../core/types";
import { type ChartPalette, resolveColor } from "../theme";
import {
  type BarIndex,
  type PlotBox,
  type ProjectedDrawing,
  type TextBoxSize,
  measure,
  projectDrawing,
} from "./model";
import type { Drawing, DrawingStyle } from "./types";

/** The canvas target Lightweight Charts hands to a pane renderer (fancy-canvas, via the chart typings). */
export type RenderTarget = Parameters<IPrimitivePaneRenderer["draw"]>[0];

export const TEXT_BOX_H = 18;
export const TEXT_PAD_X = 4;
/** Drawn handle radius (the hit radius is HANDLE_RADIUS_PX = 5). */
export const HANDLE_DRAW_R = 4.5;
/** Fill opacity of shapes (rectangle, ellipse, triangle, measure, box zoom) over their stroke colour. */
export const AREA_ALPHA = 0.08;

export interface BoxRect {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

/** One frame of drawing state, read by the renderer at paint time. */
export interface RenderFrame {
  readonly items: readonly Drawing[];
  /** In-progress drawing (valid point count) or null. */
  readonly draft: Drawing | null;
  /** Pixel dots of a draft that cannot be projected yet (one placed point). */
  readonly draftDots: readonly { readonly x: number; readonly y: number }[];
  readonly draftColor: string;
  readonly selectedId: string | null;
  readonly hiddenAll: boolean;
  readonly palette: ChartPalette;
  readonly scope: ScopeClass;
  readonly bi: BarIndex | null;
  readonly boxZoom: BoxRect | null;
  /** CSS font shorthand for labels (e.g. "12px Inter"). */
  readonly font: string;
  toX(t: number): number | null;
  toY(p: number): number | null;
  formatPrice(p: number): string;
}

// ---------------------------------------------------------------------------------------------
// Text boxes (shared by the renderer and the hit-test)
// ---------------------------------------------------------------------------------------------

/** Label shown by a text or price-note drawing. */
export function textLabel(d: Drawing, formatPrice: (p: number) => string): string {
  if (d.kind === "price-note") {
    const p = d.points[0];
    const price = p === undefined ? "—" : formatPrice(p.p);
    return d.text !== undefined && d.text !== "" ? `${price} · ${d.text}` : price;
  }
  return d.text ?? "";
}

/** Measured label sizes keyed by drawing id (filled by the renderer, read by the hit-test). */
export class TextMeasureCache {
  private readonly map = new Map<string, { readonly key: string; readonly w: number }>();

  set(id: string, key: string, w: number): void {
    this.map.set(id, { key, w });
  }

  /** The text box of a drawing: the measured width when the label and font match, else 7 px/char. */
  size(d: Drawing, label: string, font: string): TextBoxSize {
    const hit = this.map.get(d.id);
    const key = `${font}|${label}`;
    const textW = hit !== undefined && hit.key === key ? hit.w : Math.max(1, label.length) * 7;
    return { w: textW + 2 * TEXT_PAD_X, h: TEXT_BOX_H };
  }

  clear(): void {
    this.map.clear();
  }
}

/** Projects every drawing of a frame (null where not drawable or hidden). */
export function projectFrame(
  items: readonly Drawing[],
  frame: Pick<RenderFrame, "toX" | "toY" | "formatPrice" | "font">,
  plot: PlotBox,
  cache: TextMeasureCache,
): (ProjectedDrawing | null)[] {
  const textSize = (d: Drawing): TextBoxSize => cache.size(d, textLabel(d, frame.formatPrice), frame.font);
  const out: (ProjectedDrawing | null)[] = new Array<ProjectedDrawing | null>(items.length);
  for (let i = 0; i < items.length; i++) {
    const d = items[i] as Drawing;
    out[i] = d.hidden ? null : projectDrawing(d, frame.toX, frame.toY, plot, textSize);
  }
  return out;
}

// ---------------------------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------------------------

const DASHES: Readonly<Record<DrawingStyle["dash"], readonly number[]>> = {
  solid: [],
  dash: [6, 4],
  dot: [2, 3],
};

function strokeStyle(ctx: CanvasRenderingContext2D, color: string, style: DrawingStyle): void {
  ctx.strokeStyle = color;
  ctx.lineWidth = style.width;
  ctx.setLineDash(DASHES[style.dash] as number[]);
}

function paintArea(ctx: CanvasRenderingContext2D, pd: ProjectedDrawing, color: string): void {
  const area = pd.area;
  if (area === null || area.type === "text") return;
  ctx.globalAlpha = AREA_ALPHA;
  ctx.fillStyle = color;
  ctx.beginPath();
  if (area.type === "rect") {
    ctx.rect(area.x0, area.y0, area.x1 - area.x0, area.y1 - area.y0);
  } else if (area.type === "ellipse") {
    ctx.ellipse(area.cx, area.cy, Math.max(0, area.rx), Math.max(0, area.ry), 0, 0, Math.PI * 2);
  } else {
    const first = area.pts[0];
    if (first !== undefined) {
      ctx.moveTo(first.x, first.y);
      for (let i = 1; i < area.pts.length; i++) {
        const p = area.pts[i] as { x: number; y: number };
        ctx.lineTo(p.x, p.y);
      }
      ctx.closePath();
    }
  }
  ctx.fill();
  ctx.globalAlpha = 1;
  if (area.type === "ellipse") {
    ctx.beginPath();
    ctx.ellipse(area.cx, area.cy, Math.max(0, area.rx), Math.max(0, area.ry), 0, 0, Math.PI * 2);
    ctx.stroke();
  }
}

function paintSegments(ctx: CanvasRenderingContext2D, pd: ProjectedDrawing): void {
  if (pd.segments.length === 0) return;
  ctx.beginPath();
  for (const s of pd.segments) {
    ctx.moveTo(s.x0, s.y0);
    ctx.lineTo(s.x1, s.y1);
  }
  ctx.stroke();
}

function paintLabelBox(
  ctx: CanvasRenderingContext2D,
  text: string,
  cx: number,
  bottom: number,
  bg: string | null,
  fg: string | null,
): void {
  if (fg === null) return;
  const w = ctx.measureText(text).width + 2 * TEXT_PAD_X;
  const x = cx - w / 2;
  const y = bottom - TEXT_BOX_H;
  if (bg !== null) {
    ctx.fillStyle = bg;
    ctx.fillRect(x, y, w, TEXT_BOX_H);
  }
  ctx.fillStyle = fg;
  ctx.textAlign = "left";
  ctx.textBaseline = "middle";
  ctx.fillText(text, x + TEXT_PAD_X, y + TEXT_BOX_H / 2);
}

function paintDrawing(
  ctx: CanvasRenderingContext2D,
  d: Drawing,
  pd: ProjectedDrawing,
  color: string,
  frame: RenderFrame,
  cache: TextMeasureCache,
): void {
  strokeStyle(ctx, color, d.style);
  switch (d.kind) {
    case "text":
    case "price-note": {
      const area = pd.area;
      if (area === null || area.type !== "text") return;
      const label = textLabel(d, frame.formatPrice);
      cache.set(d.id, `${frame.font}|${label}`, ctx.measureText(label).width);
      if (d.kind === "price-note") {
        ctx.strokeRect(area.x, area.y, area.w, area.h);
      }
      ctx.fillStyle = color;
      ctx.textAlign = "left";
      ctx.textBaseline = "middle";
      ctx.fillText(label, area.x + TEXT_PAD_X, area.y + area.h / 2);
      return;
    }
    default:
      break;
  }
  paintArea(ctx, pd, color);
  paintSegments(ctx, pd);
  if (pd.levels.length > 0) {
    ctx.fillStyle = color;
    ctx.textAlign = "left";
    ctx.textBaseline = "bottom";
    for (const lv of pd.levels) ctx.fillText(`${lv.label} (${frame.formatPrice(lv.price)})`, lv.x0 + TEXT_PAD_X, lv.y - 2);
  }
  if (d.kind === "measure" && pd.area !== null && pd.area.type === "rect") {
    const a = d.points[0];
    const b = d.points[1];
    if (a !== undefined && b !== undefined) {
      const m = measure(a, b, frame.bi, frame.scope);
      const area = pd.area;
      paintLabelBox(
        ctx,
        m.text,
        (area.x0 + area.x1) / 2,
        area.y0 - 4,
        resolveColor(frame.palette, "surface"),
        resolveColor(frame.palette, "text"),
      );
    }
  }
}

function paintHandles(ctx: CanvasRenderingContext2D, pd: ProjectedDrawing, palette: ChartPalette): void {
  const ring = resolveColor(palette, "accent");
  if (ring === null) return;
  const fill = resolveColor(palette, "bg");
  ctx.setLineDash([]);
  ctx.lineWidth = 1;
  ctx.strokeStyle = ring;
  for (const h of pd.handles) {
    ctx.beginPath();
    ctx.arc(h.x, h.y, HANDLE_DRAW_R, 0, Math.PI * 2);
    if (fill !== null) {
      ctx.fillStyle = fill;
      ctx.fill();
    }
    ctx.stroke();
  }
}

/**
 * Paints one frame in media coordinates (CSS pixels). Hidden drawings, and drawings whose colour
 * token resolves to null, draw nothing. The selection gets 5 px handles.
 */
export function paintFrame(
  ctx: CanvasRenderingContext2D,
  size: { readonly width: number; readonly height: number },
  frame: RenderFrame,
  cache: TextMeasureCache,
): void {
  const plot: PlotBox = { w: size.width, h: size.height };
  ctx.save();
  ctx.font = frame.font;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (!frame.hiddenAll) {
    const projected = projectFrame(frame.items, frame, plot, cache);
    let selected: ProjectedDrawing | null = null;
    for (let i = 0; i < frame.items.length; i++) {
      const d = frame.items[i] as Drawing;
      const pd = projected[i];
      if (pd === null || pd === undefined) continue;
      const color = resolveColor(frame.palette, d.style.color);
      if (color === null) continue;
      paintDrawing(ctx, d, pd, color, frame, cache);
      if (d.id === frame.selectedId) selected = pd;
    }
    if (selected !== null) paintHandles(ctx, selected, frame.palette);
  }
  const draftColor = resolveColor(frame.palette, frame.draftColor);
  if (frame.draft !== null && draftColor !== null) {
    const pd = projectDrawing(frame.draft, frame.toX, frame.toY, plot, (d) =>
      cache.size(d, textLabel(d, frame.formatPrice), frame.font),
    );
    if (pd !== null) {
      paintDrawing(ctx, frame.draft, pd, draftColor, frame, cache);
      paintHandles(ctx, pd, frame.palette);
    }
  }
  if (frame.draftDots.length > 0) {
    paintHandles(
      ctx,
      { id: "", kind: "trend", handles: frame.draftDots, segments: [], area: null, levels: [] },
      frame.palette,
    );
  }
  const box = frame.boxZoom;
  const accent = resolveColor(frame.palette, "accent");
  if (box !== null && accent !== null) {
    const x = Math.min(box.x0, box.x1);
    const y = Math.min(box.y0, box.y1);
    const w = Math.abs(box.x1 - box.x0);
    const h = Math.abs(box.y1 - box.y0);
    ctx.globalAlpha = AREA_ALPHA;
    ctx.fillStyle = accent;
    ctx.fillRect(x, y, w, h);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = accent;
    ctx.lineWidth = 1;
    ctx.setLineDash(DASHES.dash as number[]);
    ctx.strokeRect(x, y, w, h);
  }
  ctx.restore();
}

// ---------------------------------------------------------------------------------------------
// The series primitive
// ---------------------------------------------------------------------------------------------

export interface DrawingsPrimitiveController {
  /** The object passed to `series.attachPrimitive` (methods only). */
  readonly primitive: ISeriesPrimitive<Time>;
  /** Asks the chart to repaint (no-op until attached). */
  requestUpdate(): void;
  /** The last painted plot size in CSS pixels, or null before the first paint. */
  lastSize(): { readonly width: number; readonly height: number } | null;
}

export interface DrawingsPrimitiveOptions {
  /** The frame to paint; null paints nothing. */
  frame(): RenderFrame | null;
  readonly cache: TextMeasureCache;
  /** Cursor hit-test for the chart's hover handling (cursor style only). */
  hover?(x: number, y: number): PrimitiveHoveredItem | null;
}

export function createDrawingsPrimitive(opts: DrawingsPrimitiveOptions): DrawingsPrimitiveController {
  let request: (() => void) | null = null;
  let size: { width: number; height: number } | null = null;

  const renderer: IPrimitivePaneRenderer = {
    draw(target: RenderTarget): void {
      target.useMediaCoordinateSpace((scope) => {
        size = { width: scope.mediaSize.width, height: scope.mediaSize.height };
        const frame = opts.frame();
        if (frame !== null) paintFrame(scope.context, scope.mediaSize, frame, opts.cache);
      });
    },
  };
  const view: IPrimitivePaneView = {
    zOrder: () => "normal",
    renderer: () => renderer,
  };
  const views: readonly IPrimitivePaneView[] = [view];

  const primitive: ISeriesPrimitive<Time> = {
    attached(param: SeriesAttachedParameter<Time>): void {
      request = param.requestUpdate;
    },
    detached(): void {
      request = null;
    },
    updateAllViews(): void {},
    paneViews: () => views,
    hitTest: (x: number, y: number) => (opts.hover === undefined ? null : opts.hover(x, y)),
  };

  return {
    primitive,
    requestUpdate(): void {
      request?.();
    },
    lastSize: () => size,
  };
}
