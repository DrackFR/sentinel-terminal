// Pointer state machine of the drawing layer (SPEC-0008 §4.4, §4.4.2): tool placement with the
// point count of `pointArity`, selection, handle drags and whole-shape moves (model functions in
// bar-index space), the magnet, box zoom (tool 8) and the measure tool (a "measure" drawing).
//
// Pointer events come from `plotEl`; coordinates are relative to its bounding rect. A gesture the
// layer takes over calls preventDefault on pointerdown (which suppresses the compatibility mouse
// events the chart pans with) and turns chart scroll/scale off until pointer-up.
import type { IChartApi, ISeriesApi, Logical, PrimitiveHoveredItem, SeriesType } from "lightweight-charts";
import type { Bars } from "../core/types";
import {
  type BarIndex,
  type HitResult,
  type MagnetMode,
  type MagnetSeriesKind,
  type PlotBox,
  type ProjectedDrawing,
  dragHandle,
  hitTest,
  isValidPointCount,
  magnetSnap,
  moveDrawing,
  pointArity,
} from "./model";
import type { BoxRect } from "./primitive";
import type { Drawing, DrawingKind, DrawingStyle, Point } from "./types";
import type { DragSession } from "./undo";

/** Pixels the pointer must travel between down and up for a press-drag-release to count as a drag. */
export const DRAG_THRESHOLD_PX = 4;
/** A path ends with a second click within this distance of its last point (a double click). */
export const PATH_FINISH_PX = 5;
/** Smallest box-zoom width that zooms. */
export const BOX_ZOOM_MIN_PX = 4;

export type PointerMode =
  | { readonly type: "cursor" }
  | { readonly type: "place"; readonly kind: DrawingKind }
  | { readonly type: "zoom-box" };

export interface InteractionHost {
  readonly chart: IChartApi;
  readonly series: ISeriesApi<SeriesType>;
  readonly plotEl: HTMLElement;
  /** False until the scope's set is loaded (pointer input is ignored meanwhile). */
  ready(): boolean;
  items(): readonly Drawing[];
  /** Replaces the items with no undo entry; `save` schedules a write. */
  replace(next: readonly Drawing[], save: boolean): void;
  /** Starts an undo drag session over the current items. */
  dragStart(): DragSession;
  /** Ends a drag session (one entry at most) and saves when `changed`. */
  dragEnd(session: DragSession, changed: boolean): void;
  /** A placement reached its final point (`client` = the pointer, for the text prompt). */
  commit(kind: DrawingKind, points: readonly Point[], client: { readonly x: number; readonly y: number }): void;
  /** Box zoom finished or was used: the tool returns to the cursor. */
  toolDone(): void;
  selectionChanged(): void;
  redraw(): void;
  barIndex(): BarIndex | null;
  bars(): Bars;
  magnet(): MagnetMode;
  seriesKind(): MagnetSeriesKind;
  hiddenAll(): boolean;
  plotBox(): PlotBox;
  /** projectDrawing of every item (null = not drawable), as painted. */
  project(items: readonly Drawing[]): readonly (ProjectedDrawing | null)[];
  styleOf(kind: DrawingKind): DrawingStyle;
}

export interface DraftState {
  readonly draft: Drawing | null;
  readonly dots: readonly { readonly x: number; readonly y: number }[];
  readonly boxZoom: BoxRect | null;
}

export interface Interaction {
  mode(): PointerMode;
  /** Switches the pointer mode; cancels anything in progress. */
  setMode(mode: PointerMode): void;
  selected(): string | null;
  select(id: string | null): void;
  /** True while a placement has points, a drag or a box zoom is in progress. */
  busy(): boolean;
  /** Cancels an in-progress placement, drag or box zoom; true when something was cancelled. */
  cancel(): boolean;
  draftState(): DraftState;
  /** Pixel hit-test as used on pointer-down (handles of the selection only, then bodies). */
  hitAt(x: number, y: number): HitResult | null;
  /** Cursor feedback for the chart's own hover handling. */
  hover(x: number, y: number): PrimitiveHoveredItem | null;
  dispose(): void;
}

interface Placing {
  readonly kind: DrawingKind;
  readonly points: Point[];
  cursor: Point | null;
  last: { x: number; y: number };
}

interface Dragging {
  readonly id: string;
  readonly handle: number | null;
  readonly base: Drawing;
  readonly startL: number;
  readonly startP: number;
  readonly session: DragSession;
  current: Drawing;
}

const NO_ID = "\u0000";
const DRAFT_ID = "draft";

export function createInteraction(host: InteractionHost): Interaction {
  let mode: PointerMode = { type: "cursor" };
  let selectedId: string | null = null;
  let placing: Placing | null = null;
  let dragging: Dragging | null = null;
  let box: { x0: number; y0: number; x1: number; y1: number } | null = null;
  /** Pointer-down position of the active gesture (null when the pointer is up or not ours). */
  let down: { x: number; y: number; id: number } | null = null;
  let savedOpts: { handleScroll: unknown; handleScale: unknown } | null = null;
  let disposed = false;

  const ts = () => host.chart.timeScale();

  const local = (ev: MouseEvent): { x: number; y: number } => {
    const r = host.plotEl.getBoundingClientRect();
    return { x: ev.clientX - r.left, y: ev.clientY - r.top };
  };

  const inPlot = (x: number, y: number): boolean => {
    const plot = host.plotBox();
    return x >= 0 && y >= 0 && x <= plot.w && y <= plot.h;
  };

  /** The model point under (x, y); the magnet applies unless `raw`. */
  const pointAt = (x: number, y: number, raw = false): Point | null => {
    const bi = host.barIndex();
    if (bi === null) return null;
    const l = ts().coordinateToLogical(x);
    const p = host.series.coordinateToPrice(y);
    if (l === null || p === null) return null;
    const t = bi.timeOf(l);
    if (t === null || !Number.isFinite(t) || !Number.isFinite(p)) return null;
    const cursor: Point = { t, p };
    const magnet = host.magnet();
    if (raw || magnet === "off") return cursor;
    return magnetSnap(cursor, bi, host.bars(), magnet, (v) => host.series.priceToCoordinate(v), host.seriesKind()).point;
  };

  const takeChart = (): void => {
    if (savedOpts !== null) return;
    const opts = host.chart.options() as unknown as { handleScroll?: unknown; handleScale?: unknown };
    savedOpts = { handleScroll: opts.handleScroll ?? true, handleScale: opts.handleScale ?? true };
    host.chart.applyOptions({ handleScroll: false, handleScale: false });
  };

  const releaseChart = (): void => {
    if (savedOpts === null) return;
    const prev = savedOpts;
    savedOpts = null;
    host.chart.applyOptions({ handleScroll: prev.handleScroll, handleScale: prev.handleScale } as Parameters<
      IChartApi["applyOptions"]
    >[0]);
  };

  const take = (ev: PointerEvent, x: number, y: number): void => {
    ev.preventDefault();
    down = { x, y, id: ev.pointerId };
    takeChart();
    try {
      host.plotEl.setPointerCapture?.(ev.pointerId);
    } catch {
      // Synthetic pointers (tests) have no capture target.
    }
  };

  const release = (ev?: PointerEvent): void => {
    if (ev !== undefined && down !== null) {
      try {
        if (host.plotEl.hasPointerCapture?.(ev.pointerId) === true) host.plotEl.releasePointerCapture(ev.pointerId);
      } catch {
        // ignore
      }
    }
    down = null;
    releaseChart();
  };

  const hitAt = (x: number, y: number): HitResult | null => {
    if (host.hiddenAll()) return null;
    const items = host.items();
    if (items.length === 0) return null;
    return hitTest(items, host.project(items), x, y, { handlesOf: selectedId ?? NO_ID });
  };

  const setSelected = (id: string | null): void => {
    if (id === selectedId) return;
    selectedId = id;
    host.selectionChanged();
    host.redraw();
  };

  const replaceOne = (next: Drawing, save: boolean): void => {
    const items = host.items();
    host.replace(
      items.map((d) => (d.id === next.id ? next : d)),
      save,
    );
  };

  const finishPlacing = (client: { x: number; y: number }): void => {
    const p = placing;
    if (p === null) return;
    placing = null;
    host.redraw();
    if (isValidPointCount(p.kind, p.points.length)) host.commit(p.kind, [...p.points], client);
  };

  const cancelDrag = (): void => {
    const d = dragging;
    if (d === null) return;
    dragging = null;
    d.session.cancel();
    if (d.current !== d.base) replaceOne(d.base, false);
  };

  const cancel = (): boolean => {
    let did = false;
    if (placing !== null) {
      placing = null;
      did = true;
    }
    if (dragging !== null) {
      cancelDrag();
      did = true;
    }
    if (box !== null) {
      box = null;
      did = true;
    }
    if (did) {
      release();
      host.redraw();
    }
    return did;
  };

  // -------------------------------------------------------------------------------------------
  // Pointer handlers
  // -------------------------------------------------------------------------------------------

  const placeDown = (ev: PointerEvent, x: number, y: number, kind: DrawingKind): void => {
    const pt = pointAt(x, y);
    if (pt === null) return;
    take(ev, x, y);
    const arity = pointArity(kind);
    if (placing === null || placing.kind !== kind) {
      placing = { kind, points: [pt], cursor: null, last: { x, y } };
    } else {
      const finishPath =
        kind === "path" &&
        placing.points.length >= arity.min &&
        Math.hypot(x - placing.last.x, y - placing.last.y) < PATH_FINISH_PX;
      if (finishPath) {
        release(ev);
        finishPlacing({ x: ev.clientX, y: ev.clientY });
        return;
      }
      placing.points.push(pt);
      placing.last = { x, y };
      placing.cursor = null;
    }
    if (placing.points.length >= arity.max) {
      release(ev);
      finishPlacing({ x: ev.clientX, y: ev.clientY });
      return;
    }
    host.redraw();
  };

  const cursorDown = (ev: PointerEvent, x: number, y: number): void => {
    const hit = hitAt(x, y);
    if (hit === null) {
      setSelected(null);
      return;
    }
    setSelected(hit.id);
    const d = host.items()[hit.index];
    if (d === undefined || d.locked) return;
    const l = ts().coordinateToLogical(x);
    const p = host.series.coordinateToPrice(y);
    if (l === null || p === null) return;
    take(ev, x, y);
    dragging = {
      id: d.id,
      handle: hit.part === "handle" ? hit.handle : null,
      base: d,
      startL: l,
      startP: p,
      session: host.dragStart(),
      current: d,
    };
  };

  const onDown = (ev: PointerEvent): void => {
    if (disposed || ev.button !== 0 || !host.ready()) return;
    const { x, y } = local(ev);
    if (!inPlot(x, y)) return;
    switch (mode.type) {
      case "zoom-box":
        take(ev, x, y);
        box = { x0: x, y0: y, x1: x, y1: y };
        host.redraw();
        return;
      case "place":
        placeDown(ev, x, y, mode.kind);
        return;
      case "cursor":
        cursorDown(ev, x, y);
        return;
    }
  };

  const onMove = (ev: PointerEvent): void => {
    if (disposed) return;
    const { x, y } = local(ev);
    if (box !== null) {
      box.x1 = x;
      box.y1 = y;
      host.redraw();
      return;
    }
    const d = dragging;
    if (d !== null) {
      const bi = host.barIndex();
      if (bi === null) return;
      let next: Drawing;
      if (d.handle !== null) {
        const to = pointAt(x, y);
        if (to === null) return;
        next = dragHandle(d.base, d.handle, to, bi);
      } else {
        const l = ts().coordinateToLogical(x);
        const p = host.series.coordinateToPrice(y);
        if (l === null || p === null) return;
        next = moveDrawing(d.base, { dl: l - d.startL, dp: p - d.startP }, bi);
      }
      if (next === d.current) return;
      d.current = next;
      replaceOne(next, false);
      d.session.move(host.items());
      return;
    }
    if (placing !== null) {
      placing.cursor = pointAt(x, y);
      host.redraw();
    }
  };

  const onUp = (ev: PointerEvent): void => {
    if (disposed) return;
    const { x, y } = local(ev);
    const start = down;
    if (box !== null) {
      const b = box;
      box = null;
      release(ev);
      host.redraw();
      if (Math.abs(b.x1 - b.x0) >= BOX_ZOOM_MIN_PX) {
        const a = ts().coordinateToLogical(Math.min(b.x0, b.x1));
        const z = ts().coordinateToLogical(Math.max(b.x0, b.x1));
        if (a !== null && z !== null) ts().setVisibleLogicalRange({ from: a as number, to: z as number });
      }
      host.toolDone();
      return;
    }
    const d = dragging;
    if (d !== null) {
      dragging = null;
      release(ev);
      host.dragEnd(d.session, d.current !== d.base);
      return;
    }
    if (placing !== null && start !== null) {
      const moved = Math.hypot(x - start.x, y - start.y) >= DRAG_THRESHOLD_PX;
      release(ev);
      if (!moved) return;
      const pt = pointAt(x, y);
      if (pt === null) return;
      placing.points.push(pt);
      placing.last = { x, y };
      placing.cursor = null;
      if (placing.points.length >= pointArity(placing.kind).max) finishPlacing({ x: ev.clientX, y: ev.clientY });
      else host.redraw();
      return;
    }
    if (start !== null) release(ev);
  };

  const onCancel = (): void => {
    if (dragging !== null || box !== null) cancel();
    else release();
  };

  host.plotEl.addEventListener("pointerdown", onDown);
  host.plotEl.addEventListener("pointermove", onMove);
  host.plotEl.addEventListener("pointerup", onUp);
  host.plotEl.addEventListener("pointercancel", onCancel);

  return {
    mode: () => mode,
    setMode(next: PointerMode): void {
      cancel();
      mode = next;
      host.redraw();
    },
    selected: () => selectedId,
    select: setSelected,
    busy: () => (placing !== null && placing.points.length > 0) || dragging !== null || box !== null,
    cancel,
    draftState(): DraftState {
      const boxZoom = box === null ? null : { x0: box.x0, y0: box.y0, x1: box.x1, y1: box.y1 };
      if (placing === null) return { draft: null, dots: [], boxZoom };
      const pts = placing.cursor === null ? [...placing.points] : [...placing.points, placing.cursor];
      const style = host.styleOf(placing.kind);
      const make = (kind: DrawingKind, points: readonly Point[]): Drawing => ({
        id: DRAFT_ID,
        kind,
        points,
        style,
        locked: false,
        hidden: false,
      });
      if (pts.length >= 2 && isValidPointCount(placing.kind, pts.length)) {
        return { draft: make(placing.kind, pts), dots: [], boxZoom };
      }
      if (pts.length >= 2) return { draft: make("path", pts), dots: [], boxZoom };
      const dots: { x: number; y: number }[] = [];
      const bi = host.barIndex();
      for (const pt of pts) {
        const l = bi === null ? null : bi.logicalOf(pt.t);
        const px = l === null ? null : ts().logicalToCoordinate(l as Logical);
        const py = host.series.priceToCoordinate(pt.p);
        if (px !== null && py !== null) dots.push({ x: px, y: py });
      }
      return { draft: null, dots, boxZoom };
    },
    hitAt,
    hover(x: number, y: number): PrimitiveHoveredItem | null {
      if (mode.type !== "cursor" || disposed) return null;
      const hit = hitAt(x, y);
      if (hit === null) return null;
      const d = host.items()[hit.index];
      const cursorStyle = d === undefined || d.locked ? "default" : hit.part === "handle" ? "pointer" : "move";
      return { externalId: hit.id, zOrder: "normal", cursorStyle };
    },
    dispose(): void {
      if (disposed) return;
      cancel();
      disposed = true;
      release();
      host.plotEl.removeEventListener("pointerdown", onDown);
      host.plotEl.removeEventListener("pointermove", onMove);
      host.plotEl.removeEventListener("pointerup", onUp);
      host.plotEl.removeEventListener("pointercancel", onCancel);
    },
  };
}
