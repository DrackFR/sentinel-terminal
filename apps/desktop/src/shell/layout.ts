// Launchpad page model (SPEC-0020 §4.5): free-floating panels in integer px on an 8px grid, z-order,
// maximize, lock, snap, dock / tile / cascade presets, layout undo / redo and ticker-group sync.
// Pure state (no DOM). All geometry comes from geometry.ts.
import type { CanonicalIdentity } from "../registry/contracts";
import type { IconName } from "../ui/icons";
import { type FreshnessMeta, normalizeFreshness, pendingFreshness } from "./FreshnessBadge";
import {
  type CanvasSize,
  DEFAULT_CANVAS,
  type DockZone,
  GRID_PX,
  GUTTER_PX,
  MIN_PANEL,
  type Rect,
  cascadeRects,
  clampMove,
  dockRect,
  isUsableCanvas,
  normalizeRect,
  placeRect,
  repairRects,
  tileRect,
} from "./geometry";
import type { PersistedPageV1, PersistedPanelV1 } from "./persistence";

export { GRID_PX, GUTTER_PX, MIN_PANEL };
export type { CanvasSize, DockZone, Rect };

export const MAX_PANELS_PER_PAGE = 12;
export const UNDO_LIMIT = 100;
/** Persisted tab, page and panel ids keep a numeric suffix of at most this many digits (a safe integer); longer ones are re-keyed. */
export const MAX_ID_DIGITS = 9;
/** z values are renumbered once they pass this bound. */
export const Z_NORMALIZE_AT = 10_000;

export type TickerGroup = "A" | "B" | "C" | "D" | "None";
export const TICKER_GROUPS: readonly TickerGroup[] = ["A", "B", "C", "D", "None"];

export type PresetId = "16:9" | "32:9";

export interface LayoutPreset {
  readonly id: PresetId;
  readonly label: string;
  readonly cols: number;
  readonly rows: number;
  readonly maxPanels: 12;
}

/** Tile templates (cells of `autoTile`, mapped to fractions of the canvas). */
export const PRESETS: Readonly<Record<PresetId, LayoutPreset>> = {
  "16:9": { id: "16:9", label: "16:9 notebook", cols: 12, rows: 8, maxPanels: 12 },
  "32:9": { id: "32:9", label: "32:9 ultrawide", cols: 24, rows: 6, maxPanels: 12 },
};

export type Direction = "left" | "right" | "up" | "down";
export type ZoomLevel = "fit" | number;

/**
 * Demo-only header action (§4.14, prototype 02: the G header's ALRT bell, P1b). It is the entry point
 * of a function that is not in the catalog yet: activating it opens a popover that says so.
 */
export interface DemoHeaderAction {
  readonly icon: IconName;
  /** Function code shown in the popover chip, e.g. "ALRT". */
  readonly code: string;
  /** Button label and tooltip, e.g. "New alert (ALRT)". */
  readonly label: string;
  /** Popover title, e.g. "New price alert". */
  readonly title: string;
}

/** Demo-only header text (§4.14). `sec` is the selector's visible text (e.g. "AAPL US" + "EQ"). */
export interface DisplayOverride {
  chip?: string;
  title?: string;
  suffix?: string;
  sec?: { text: string; cls: string };
  action?: DemoHeaderAction;
}

export interface PanelState {
  id: string;
  commandCode: string;
  /** Command exactly as typed (alias preserved), e.g. GIP5 for canonical GIP. */
  invokedCode: string;
  title: string;
  symbol?: string;
  figi?: string;
  exchange?: string;
  assetClass?: string;
  modifier?: string;
  group: TickerGroup;
  /** Integer CSS px in canvas coordinates (zoom 1). */
  rect: Rect;
  freshness: FreshnessMeta;
  /** Stacking order; focus raises to max + 1. */
  z: number;
  /** Demo-only header text (§4.14); never set by the dispatcher. */
  displayOverride?: DisplayOverride;
  /** S4/D2: a "mock" FIGI is never kept on a live DataHub. */
  figiOrigin?: "mock" | "verified";
  /** Last active function tab (PanelHost). */
  functionTab?: string;
  /** Live identity resolution of a typed symbol that has no FIGI yet (transient, never saved). */
  identityStatus?: "unresolved";
}

/** Full data identity of a panel / ticker group (Rule D1). */
export interface PanelIdentity {
  readonly symbol: string;
  readonly figi: string;
  readonly exchange?: string;
  readonly assetClass?: string;
  readonly figiOrigin?: "mock" | "verified";
}

/** Shape unchanged since SPEC-0005 (imported by the protected dispatcher). */
export interface PanelSpec {
  commandCode: string;
  /** Defaults to `commandCode` when omitted. */
  invokedCode?: string;
  title: string;
  symbol?: string;
  figi?: string;
  exchange?: string;
  assetClass?: string;
  modifier?: string;
  group?: TickerGroup;
  freshness: FreshnessMeta;
}

interface Snapshot {
  presetId: PresetId;
  panels: PanelState[];
  focusedId: string | undefined;
  maximizedId: string | undefined;
  groupSymbols: [TickerGroup, PanelIdentity][];
}

function clonePanel(p: PanelState): PanelState {
  const c: PanelState = { ...p, rect: { ...p.rect }, freshness: { ...p.freshness } };
  if (p.displayOverride !== undefined) c.displayOverride = { ...p.displayOverride, ...(p.displayOverride.sec !== undefined ? { sec: { ...p.displayOverride.sec } } : {}) };
  return c;
}

/** Data identity of a panel (D5): what its freshness badge is about. */
function identityKey(p: PanelState): string {
  return [p.commandCode, p.invokedCode, p.symbol ?? "", p.figi ?? "", p.exchange ?? "", p.assetClass ?? "", p.modifier ?? ""].join("|");
}

/** The panel's full identity, or undefined while it has no symbol + FIGI. */
function identityOf(p: PanelState): PanelIdentity | undefined {
  if (p.symbol === undefined || p.figi === undefined) {
    return undefined;
  }
  return {
    symbol: p.symbol,
    figi: p.figi,
    ...(p.exchange !== undefined ? { exchange: p.exchange } : {}),
    ...(p.assetClass !== undefined ? { assetClass: p.assetClass } : {}),
    ...(p.figiOrigin !== undefined ? { figiOrigin: p.figiOrigin } : {}),
  };
}

const sameRect = (a: Rect, b: Rect): boolean => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;

/** Evenly tiles `n` panels onto a `cols` x `rows` grid (last row stretches to fill). */
export function autoTile(n: number, cols: number, rows: number): Rect[] {
  if (n <= 0) {
    return [];
  }
  const c = Math.min(n, Math.max(1, Math.ceil(Math.sqrt((n * cols) / rows))));
  const r = Math.ceil(n / c);
  const rects: Rect[] = [];
  for (let row = 0; row < r; row += 1) {
    const inRow = row === r - 1 ? n - c * (r - 1) : c;
    const y0 = Math.floor((row * rows) / r);
    const y1 = Math.floor(((row + 1) * rows) / r);
    for (let col = 0; col < inRow; col += 1) {
      const x0 = Math.floor((col * cols) / inRow);
      const x1 = Math.floor(((col + 1) * cols) / inRow);
      rects.push({ x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
    }
  }
  return rects;
}

/** Pixel rects of the `preset` tile template for `n` panels on canvas `c` (GUTTER_PX gaps). */
export function presetRects(n: number, preset: PresetId, c: CanvasSize): Rect[] {
  const { cols, rows } = PRESETS[preset];
  return autoTile(n, cols, rows).map((cell) =>
    tileRect({ x0: cell.x / cols, x1: (cell.x + cell.w) / cols, y0: cell.y / rows, y1: (cell.y + cell.h) / rows }, c),
  );
}

type Listener = () => void;

export interface LayoutOptions {
  preset?: PresetId;
  canvas?: CanvasSize;
  idPrefix?: string;
}

export class LayoutManager {
  private presetId: PresetId;
  private panelList: PanelState[] = [];
  private focusedId: string | undefined;
  private maximized: string | undefined;
  private isLocked = false;
  private snapOn = true;
  private zoomLevel: ZoomLevel = 1;
  private canvas: CanvasSize;
  private groupSymbols = new Map<TickerGroup, PanelIdentity>();
  private undoStack: Snapshot[] = [];
  private redoStack: Snapshot[] = [];
  private listeners = new Set<Listener>();
  private seq = 0;
  private readonly idPrefix: string;
  private rev = 0;
  /** Number of rects repaired when this page was built from persisted data. */
  repairedOnLoad = 0;

  constructor(opts: LayoutOptions = {}) {
    this.presetId = opts.preset ?? "32:9";
    this.canvas = opts.canvas !== undefined && isUsableCanvas(opts.canvas) ? { ...opts.canvas } : { ...DEFAULT_CANVAS };
    this.idPrefix = opts.idPrefix ?? "";
  }

  // --- observation --------------------------------------------------------
  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  /**
   * Notifies listeners. `persisted` marks a change of persisted state (anything but freshness),
   * so the workspace schedules a debounced save only for those.
   */
  private notify(persisted = true): void {
    if (persisted) {
      this.rev += 1;
    }
    for (const l of [...this.listeners]) {
      l();
    }
  }

  /** Increments on every change of persisted state. */
  get revision(): number {
    return this.rev;
  }

  get preset(): LayoutPreset {
    return PRESETS[this.presetId];
  }

  get panels(): readonly PanelState[] {
    return this.panelList;
  }

  get focusedPanelId(): string | undefined {
    return this.focusedId;
  }

  get focusedPanel(): PanelState | undefined {
    return this.getPanel(this.focusedId);
  }

  get maximizedId(): string | undefined {
    return this.maximized;
  }

  get locked(): boolean {
    return this.isLocked;
  }

  get snap(): boolean {
    return this.snapOn;
  }

  get zoom(): ZoomLevel {
    return this.zoomLevel;
  }

  get canvasSize(): CanvasSize {
    return { ...this.canvas };
  }

  get undoDepth(): number {
    return this.undoStack.length;
  }

  get redoDepth(): number {
    return this.redoStack.length;
  }

  getPanel(id: string | undefined): PanelState | undefined {
    return id === undefined ? undefined : this.panelList.find((p) => p.id === id);
  }

  /** Panels in ascending z order (back to front). */
  get panelsByZ(): readonly PanelState[] {
    return [...this.panelList].sort((a, b) => a.z - b.z);
  }

  // --- undo ---------------------------------------------------------------
  private snapshot(): Snapshot {
    return {
      presetId: this.presetId,
      panels: this.panelList.map(clonePanel),
      focusedId: this.focusedId,
      maximizedId: this.maximized,
      groupSymbols: [...this.groupSymbols.entries()].map(([g, v]) => [g, { ...v }]),
    };
  }

  private static pushBounded(stack: Snapshot[], snap: Snapshot): void {
    stack.push(snap);
    if (stack.length > UNDO_LIMIT) {
      stack.shift();
    }
  }

  /** Records the state before a layout change; a new change invalidates the redo history. */
  private pushUndo(): void {
    LayoutManager.pushBounded(this.undoStack, this.snapshot());
    this.redoStack = [];
  }

  /**
   * Restores a snapshot (undo / redo). D5: freshness belongs to the live data identity, never to
   * the snapshot. A panel whose identity matches the current one keeps its current badge; a changed
   * or re-created identity drops back to pending/STALE until its own subscription delivers.
   */
  private restore(snap: Snapshot): void {
    const current = new Map<string, PanelState>();
    for (const p of this.panelList) {
      current.set(p.id, p);
    }
    this.presetId = snap.presetId;
    this.panelList = snap.panels.map((p) => {
      const cur = current.get(p.id);
      p.freshness = cur !== undefined && identityKey(cur) === identityKey(p) ? { ...cur.freshness } : pendingFreshness();
      return p;
    });
    this.focusedId = snap.focusedId;
    this.maximized = this.getPanel(snap.maximizedId) !== undefined ? snap.maximizedId : undefined;
    this.groupSymbols = new Map(snap.groupSymbols);
    this.notify();
  }

  /** Refused while locked: an undo or redo would move, open or close panels on a locked page. */
  undo(): boolean {
    if (this.isLocked) return false;
    const snap = this.undoStack.pop();
    if (snap === undefined) {
      return false;
    }
    LayoutManager.pushBounded(this.redoStack, this.snapshot());
    this.restore(snap);
    return true;
  }

  redo(): boolean {
    if (this.isLocked) return false;
    const snap = this.redoStack.pop();
    if (snap === undefined) {
      return false;
    }
    LayoutManager.pushBounded(this.undoStack, this.snapshot());
    this.restore(snap);
    return true;
  }

  // --- panels -------------------------------------------------------------
  private maxZ(): number {
    return this.panelList.reduce((m, p) => Math.max(m, p.z), 0);
  }

  private nextId(): string {
    this.seq += 1;
    return `${this.idPrefix}panel-${this.seq}`;
  }

  /** Opens a panel (one undo entry; allowed on locked pages). Undefined at MAX_PANELS_PER_PAGE. */
  openPanel(spec: PanelSpec, at?: Rect): PanelState | undefined {
    if (this.panelList.length >= MAX_PANELS_PER_PAGE) {
      return undefined;
    }
    const anchor = this.focusedPanel ?? this.panelsByZ[this.panelsByZ.length - 1];
    const placed = at !== undefined ? normalizeRect(at) : null;
    const rect =
      placed ??
      placeRect(
        this.panelList.map((p) => p.rect),
        this.canvas,
        anchor?.rect,
      );
    this.pushUndo();
    const group = spec.group ?? "None";
    const shared = group === "None" ? undefined : this.groupSymbols.get(group);
    const panel: PanelState = {
      id: this.nextId(),
      commandCode: spec.commandCode,
      invokedCode: spec.invokedCode ?? spec.commandCode,
      title: spec.title,
      group,
      rect,
      freshness: normalizeFreshness(spec.freshness),
      z: this.maxZ() + 1,
    };
    // A panel joining a group with a current identity adopts that full identity.
    const source: Partial<PanelIdentity> = shared ?? spec;
    if (source.symbol !== undefined) panel.symbol = source.symbol;
    if (source.figi !== undefined) panel.figi = source.figi;
    if (source.exchange !== undefined) panel.exchange = source.exchange;
    if (source.assetClass !== undefined) panel.assetClass = source.assetClass;
    if (shared?.figiOrigin !== undefined) panel.figiOrigin = shared.figiOrigin;
    if (spec.modifier !== undefined) panel.modifier = spec.modifier;
    this.panelList.push(panel);
    this.focusedId = panel.id;
    this.maximized = undefined;
    const identity = identityOf(panel);
    if (group !== "None" && identity !== undefined) {
      this.groupSymbols.set(group, identity);
      this.propagate(group, identity);
    }
    this.normalizeZ();
    this.notify();
    return panel;
  }

  /** Marks the FIGI of a panel as coming from the mock resolver (S4/D2). No undo entry. */
  markFigiOrigin(id: string, origin: "mock" | "verified"): void {
    const p = this.getPanel(id);
    if (p !== undefined && p.figi !== undefined && p.figiOrigin !== origin) {
      p.figiOrigin = origin;
      this.notify();
    }
  }

  /** Demo-only header override (§4.14). No undo entry. */
  setDisplayOverride(id: string, override: PanelState["displayOverride"]): void {
    const p = this.getPanel(id);
    if (p === undefined) return;
    if (override === undefined) delete p.displayOverride;
    else p.displayOverride = { ...override };
    this.notify(false);
  }

  closePanel(id: string): boolean {
    if (this.isLocked) {
      return false;
    }
    const idx = this.panelList.findIndex((p) => p.id === id);
    if (idx < 0) {
      return false;
    }
    this.pushUndo();
    this.panelList.splice(idx, 1);
    if (this.maximized === id) {
      this.maximized = undefined;
    }
    if (this.focusedId === id) {
      const next = this.panelList[Math.min(idx, this.panelList.length - 1)];
      this.focusedId = next?.id;
    }
    this.notify();
    return true;
  }

  closeFocused(): boolean {
    return this.focusedId === undefined ? false : this.closePanel(this.focusedId);
  }

  /** Renumbers z to 1..n (stable order) once values pass Z_NORMALIZE_AT. */
  private normalizeZ(): void {
    if (this.maxZ() <= Z_NORMALIZE_AT) return;
    this.panelsByZ.forEach((p, i) => {
      p.z = i + 1;
    });
  }

  /** Moves focus and raises the panel to the front. No undo entry. */
  focus(id: string): boolean {
    const p = this.getPanel(id);
    if (p === undefined) {
      return false;
    }
    const top = this.maxZ();
    const raise = p.z !== top || this.panelList.some((o) => o !== p && o.z === top);
    if (this.focusedId === id && !raise) {
      return true;
    }
    this.focusedId = id;
    if (raise) {
      p.z = top + 1;
      this.normalizeZ();
    }
    this.notify();
    return true;
  }

  /** Tab / Shift+Tab focus cycling in opening order; focus raises z. */
  cycleFocus(delta: 1 | -1): string | undefined {
    const n = this.panelList.length;
    if (n === 0) {
      return undefined;
    }
    const idx = this.panelList.findIndex((p) => p.id === this.focusedId);
    const nextIdx = idx < 0 ? (delta > 0 ? 0 : n - 1) : (idx + delta + n) % n;
    const next = this.panelList[nextIdx] as PanelState;
    this.focus(next.id);
    return next.id;
  }

  toggleMaximize(id: string): boolean {
    if (this.getPanel(id) === undefined) {
      return false;
    }
    this.maximized = this.maximized === id ? undefined : id;
    if (this.maximized !== undefined) {
      this.focusedId = id;
    }
    this.notify();
    return true;
  }

  restoreMaximized(): boolean {
    if (this.maximized === undefined) {
      return false;
    }
    this.maximized = undefined;
    this.notify();
    return true;
  }

  setLocked(locked: boolean): void {
    if (this.isLocked !== locked) {
      this.isLocked = locked;
      this.notify();
    }
  }

  setSnap(snap: boolean): void {
    if (this.snapOn !== snap) {
      this.snapOn = snap;
      this.notify();
    }
  }

  setZoom(zoom: ZoomLevel): void {
    if (this.zoomLevel !== zoom) {
      this.zoomLevel = zoom;
      this.notify();
    }
  }

  /** A size below MIN_CANVAS is ignored (the last usable size is kept). */
  setCanvas(size: CanvasSize): void {
    if (!isUsableCanvas(size)) {
      return;
    }
    const next = { width: Math.round(size.width), height: Math.round(size.height) };
    if (next.width !== this.canvas.width || next.height !== this.canvas.height) {
      this.canvas = next;
      this.notify(false);
    }
  }

  // --- geometry (undoable; refused while locked) -----------------------------
  private applyRect(id: string, rect: Rect): boolean {
    const p = this.getPanel(id);
    if (p === undefined || this.isLocked || sameRect(p.rect, rect)) {
      return false;
    }
    this.pushUndo();
    p.rect = { ...rect };
    this.notify();
    return true;
  }

  /** End of a pointer gesture (rect already snapped). False when the rect is corrupt. */
  commitRect(id: string, rect: Rect): boolean {
    const r = normalizeRect(rect);
    return r === null ? false : this.applyRect(id, r);
  }

  dockPanel(id: string, zone: DockZone): boolean {
    return this.applyRect(id, dockRect(zone, this.canvas));
  }

  /** Keyboard move: GRID_PX step from the current position; toEdge: canvas edge minus GUTTER_PX. */
  movePanel(id: string, dir: Direction, toEdge = false): boolean {
    const p = this.getPanel(id);
    if (p === undefined) {
      return false;
    }
    const { width: W, height: H } = this.canvas;
    const r = { ...p.rect };
    if (toEdge) {
      if (dir === "left") r.x = GUTTER_PX;
      if (dir === "right") r.x = W - GUTTER_PX - r.w;
      if (dir === "up") r.y = GUTTER_PX;
      if (dir === "down") r.y = H - GUTTER_PX - r.h;
      return this.applyRect(id, clampMove(r, this.canvas));
    }
    if (dir === "left") r.x -= GRID_PX;
    if (dir === "right") r.x += GRID_PX;
    if (dir === "up") r.y -= GRID_PX;
    if (dir === "down") r.y += GRID_PX;
    // One step moves at most GRID_PX and only in its own direction: a panel left past the canvas
    // (the host shrank after it was arranged) steps back in 8px instead of jumping inside, and is
    // never pushed further out nor pulled in on the other axis.
    const c = clampMove(r, this.canvas);
    const from = p.rect;
    return this.applyRect(id, {
      x: Math.min(Math.max(c.x, Math.min(from.x, r.x)), Math.max(from.x, r.x)),
      y: Math.min(Math.max(c.y, Math.min(from.y, r.y)), Math.max(from.y, r.y)),
      w: r.w,
      h: r.h,
    });
  }

  /** Alt+Arrow: right/down grow, left/up shrink by GRID_PX. toEdge: expand to that canvas edge. */
  resizePanel(id: string, dir: Direction, toEdge = false): boolean {
    const p = this.getPanel(id);
    if (p === undefined) {
      return false;
    }
    const { width: W, height: H } = this.canvas;
    const r = { ...p.rect };
    if (toEdge) {
      if (dir === "right") r.w = Math.max(MIN_PANEL.w, W - GUTTER_PX - r.x);
      if (dir === "down") r.h = Math.max(MIN_PANEL.h, H - GUTTER_PX - r.y);
      if (dir === "left" && r.x > GUTTER_PX) {
        r.w = r.x + r.w - GUTTER_PX;
        r.x = GUTTER_PX;
      }
      if (dir === "up" && r.y > GUTTER_PX) {
        r.h = r.y + r.h - GUTTER_PX;
        r.y = GUTTER_PX;
      }
    } else {
      // Grow is capped at the canvas edge but never shrinks a panel that already extends past it.
      if (dir === "right") r.w = Math.max(r.w, Math.min(r.w + GRID_PX, Math.max(MIN_PANEL.w, W - r.x)));
      if (dir === "down") r.h = Math.max(r.h, Math.min(r.h + GRID_PX, Math.max(MIN_PANEL.h, H - r.y)));
      if (dir === "left") r.w = Math.max(MIN_PANEL.w, r.w - GRID_PX);
      if (dir === "up") r.h = Math.max(MIN_PANEL.h, r.h - GRID_PX);
    }
    return this.applyRect(id, r);
  }

  /** cascadeRects over all panels in ascending z order; one undo entry. */
  cascade(): boolean {
    if (this.isLocked || this.panelList.length === 0) {
      return false;
    }
    const order = this.panelsByZ;
    const rects = cascadeRects(order.length, this.canvas);
    this.pushUndo();
    order.forEach((p, i) => {
      p.rect = { ...(rects[i] as Rect) };
    });
    this.maximized = undefined;
    this.notify();
    return true;
  }

  /** Non-overlapping tile of every panel over the canvas; sets the page preset. One undo entry. */
  tile(preset: PresetId): boolean {
    if (this.isLocked) {
      return false;
    }
    const rects = presetRects(this.panelList.length, preset, this.canvas);
    const changed = preset !== this.presetId || this.panelList.some((p, i) => !sameRect(p.rect, rects[i] as Rect));
    if (!changed) {
      return false;
    }
    this.pushUndo();
    this.presetId = preset;
    this.panelList.forEach((p, i) => {
      p.rect = { ...(rects[i] as Rect) };
    });
    this.maximized = undefined;
    this.notify();
    return true;
  }

  /** Alias of tile (compat). */
  setPreset(id: PresetId): boolean {
    return this.tile(id);
  }

  /** Screen load into this page: one undo entry. Restored panels start pending (D5). */
  replaceWith(page: PersistedPageV1, opts: { live?: boolean } = {}): boolean {
    if (this.isLocked) {
      return false;
    }
    const built = LayoutManager.fromPersisted(page, { live: opts.live ?? false, canvas: this.canvas });
    this.pushUndo();
    this.presetId = built.presetId;
    this.panelList = built.panelList.map((p) => {
      const c = clonePanel(p);
      c.id = this.nextId();
      return c;
    });
    const idMap = new Map(built.panelList.map((p, i) => [p.id, (this.panelList[i] as PanelState).id]));
    this.focusedId = built.focusedId === undefined ? this.panelList[0]?.id : idMap.get(built.focusedId);
    this.maximized = undefined;
    this.groupSymbols = new Map(built.groupSymbols);
    this.notify();
    return true;
  }

  // --- ticker groups ------------------------------------------------------
  /**
   * Sets symbol, FIGI, exchange and asset class exactly from `identity` (an absent optional field is
   * deleted). D5: a changed symbol or FIGI drops the old badge back to pending/STALE.
   */
  private static applyIdentity(panel: PanelState, identity: PanelIdentity): void {
    delete panel.identityStatus;
    const changed = panel.symbol !== identity.symbol || panel.figi !== identity.figi;
    panel.symbol = identity.symbol;
    panel.figi = identity.figi;
    if (identity.exchange !== undefined) panel.exchange = identity.exchange;
    else delete panel.exchange;
    if (identity.assetClass !== undefined) panel.assetClass = identity.assetClass;
    else delete panel.assetClass;
    if (identity.figiOrigin !== undefined) panel.figiOrigin = identity.figiOrigin;
    else delete panel.figiOrigin;
    if (changed) {
      panel.freshness = pendingFreshness();
    }
  }

  private propagate(group: TickerGroup, identity: PanelIdentity): void {
    if (group === "None") {
      return;
    }
    for (const p of this.panelList) {
      if (p.group === group) {
        LayoutManager.applyIdentity(p, identity);
      }
    }
  }

  /** Assigns a panel to group A-D/None. Joining a group adopts that group's current symbol. Refused while locked. */
  setGroup(id: string, group: TickerGroup): boolean {
    if (this.isLocked) return false;
    const panel = this.getPanel(id);
    if (panel === undefined || panel.group === group) {
      return false;
    }
    this.pushUndo();
    panel.group = group;
    if (group !== "None") {
      const shared = this.groupSymbols.get(group);
      const own = identityOf(panel);
      if (shared !== undefined) {
        LayoutManager.applyIdentity(panel, shared);
      } else if (own !== undefined) {
        // Seeding the group: existing (blank) members adopt the first full identity.
        this.groupSymbols.set(group, own);
        this.propagate(group, own);
      }
    }
    this.notify();
    return true;
  }

  /**
   * Widget navigation (user action): propagates to the panel's non-None group. Refused while locked.
   * `origin` stamps the FIGI's provenance (S4/D2): the shell passes "mock" on the mock path, so a
   * synthetic FIGI never persists without its origin. Without an origin the FIGI counts as
   * unverified and a live restore drops it until resolution.
   */
  setSymbol(id: string, figi: string, symbol: string, origin?: "mock" | "verified"): boolean {
    if (this.isLocked) return false;
    const panel = this.getPanel(id);
    if (panel === undefined) {
      return false;
    }
    this.pushUndo();
    const identity: PanelIdentity = { symbol, figi, ...(origin !== undefined ? { figiOrigin: origin } : {}) };
    LayoutManager.applyIdentity(panel, identity);
    if (panel.group !== "None") {
      this.groupSymbols.set(panel.group, identity);
      this.propagate(panel.group, identity);
    }
    this.notify();
    return true;
  }

  /**
   * Header security selector (user action, one undo entry). Without a FIGI (live path before
   * resolution) the panel keeps no FIGI; its group members follow the symbol the same way.
   */
  retargetSecurity(
    id: string,
    target: { symbol: string; figi?: string; exchange?: string; assetClass?: string; figiOrigin?: "mock" | "verified" },
  ): boolean {
    if (this.isLocked) return false;
    const panel = this.getPanel(id);
    if (panel === undefined) {
      return false;
    }
    this.pushUndo();
    const apply = (p: PanelState): void => {
      const changed = p.symbol !== target.symbol || p.figi !== target.figi;
      p.symbol = target.symbol;
      if (target.figi !== undefined) p.figi = target.figi;
      else delete p.figi;
      if (target.exchange !== undefined) p.exchange = target.exchange;
      else delete p.exchange;
      if (target.assetClass !== undefined) p.assetClass = target.assetClass;
      else delete p.assetClass;
      if (target.figi !== undefined && target.figiOrigin !== undefined) p.figiOrigin = target.figiOrigin;
      else delete p.figiOrigin;
      if (changed) p.freshness = pendingFreshness();
    };
    apply(panel);
    if (panel.group !== "None") {
      const identity = identityOf(panel);
      if (identity !== undefined) {
        this.groupSymbols.set(panel.group, identity);
      } else {
        this.groupSymbols.delete(panel.group);
      }
      for (const p of this.panelList) {
        if (p !== panel && p.group === panel.group) apply(p);
      }
    }
    this.notify();
    return true;
  }

  /**
   * Applies a live identity resolution WITHOUT pushUndo() (SPEC-0011 §4.5). No-op (false) if the
   * panel is gone or its symbol changed since the resolution started. Exchange / asset class fall
   * back to the panel's typed values when the identity omits them.
   */
  applyResolvedIdentity(panelId: string, expectedSymbol: string, identity: CanonicalIdentity): boolean {
    const panel = this.getPanel(panelId);
    if (panel === undefined || panel.symbol !== expectedSymbol) {
      return false;
    }
    const exchange = identity.exchange ?? panel.exchange;
    const assetClass = identity.assetClass ?? panel.assetClass;
    const full: PanelIdentity = {
      symbol: identity.symbolDisplay,
      figi: identity.figi,
      figiOrigin: "verified",
      ...(exchange !== undefined ? { exchange } : {}),
      ...(assetClass !== undefined ? { assetClass } : {}),
    };
    LayoutManager.applyIdentity(panel, full);
    if (panel.group !== "None") {
      this.groupSymbols.set(panel.group, full);
      this.propagate(panel.group, full);
    }
    this.notify();
    return true;
  }

  /**
   * Marks a panel whose typed symbol could not be resolved to a listing (no undo entry), so its
   * widget can say so instead of "no security". No-op when the symbol changed meanwhile.
   */
  markIdentityUnresolved(panelId: string, expectedSymbol: string): boolean {
    const panel = this.getPanel(panelId);
    if (panel === undefined || panel.symbol !== expectedSymbol || panel.figi !== undefined) return false;
    if (panel.identityStatus === "unresolved") return true;
    panel.identityStatus = "unresolved";
    this.notify(false);
    return true;
  }

  setFreshness(id: string, meta: FreshnessMeta): void {
    const panel = this.getPanel(id);
    if (panel !== undefined) {
      panel.freshness = normalizeFreshness(meta);
      this.notify(false);
    }
  }

  setFunctionTab(id: string, tabId: string): void {
    const panel = this.getPanel(id);
    if (panel !== undefined && panel.functionTab !== tabId) {
      panel.functionTab = tabId;
      this.notify();
    }
  }

  // --- persistence --------------------------------------------------------
  toPersisted(): PersistedPageV1 {
    const page: PersistedPageV1 = {
      id: this.idPrefix === "" ? "page" : this.idPrefix.replace(/[:/]+$/, ""),
      name: "",
      preset: this.presetId,
      locked: this.isLocked,
      snap: this.snapOn,
      zoom: this.zoomLevel,
      panels: this.panelList.map((p) => {
        const out: PersistedPanelV1 = {
          id: p.id,
          commandCode: p.commandCode,
          invokedCode: p.invokedCode,
          title: p.title,
          group: p.group,
          rect: { ...p.rect },
          z: p.z,
        };
        if (p.symbol !== undefined) out.symbol = p.symbol;
        if (p.figi !== undefined) out.figi = p.figi;
        if (p.figi !== undefined && p.figiOrigin !== undefined) out.figiOrigin = p.figiOrigin;
        if (p.exchange !== undefined) out.exchange = p.exchange;
        if (p.assetClass !== undefined) out.assetClass = p.assetClass;
        if (p.modifier !== undefined) out.modifier = p.modifier;
        if (p.functionTab !== undefined) out.functionTab = p.functionTab;
        return out;
      }),
    };
    if (this.focusedId !== undefined) page.focusedId = this.focusedId;
    if (this.maximized !== undefined) page.maximizedId = this.maximized;
    return page;
  }

  /**
   * Builds a page from persisted data. Every panel starts pending (D5). Under a live DataHub every
   * FIGI whose origin is not "verified" (a "mock" or a missing origin) is dropped until resolution
   * (S4/D2). Corrupt rects are re-placed with placeRect over the panels
   * already accepted; `repairedOnLoad` reports how many.
   */
  static fromPersisted(page: PersistedPageV1, opts: { live: boolean; canvas?: CanvasSize; idPrefix?: string }): LayoutManager {
    const m = new LayoutManager({
      preset: page.preset,
      ...(opts.canvas !== undefined ? { canvas: opts.canvas } : {}),
      idPrefix: opts.idPrefix ?? "",
    });
    const panels = page.panels.slice(0, MAX_PANELS_PER_PAGE);
    const { rects, repaired } = repairRects(
      panels.map((p) => p.rect as unknown),
      (_i, accepted) => placeRect(accepted, m.canvas),
    );
    m.repairedOnLoad = repaired.length;
    let maxSeq = 0;
    m.panelList = panels.map((p, i) => {
      const st: PanelState = {
        id: p.id,
        commandCode: p.commandCode,
        invokedCode: p.invokedCode,
        title: p.title,
        group: p.group,
        rect: rects[i] as Rect,
        z: Number.isFinite(p.z) ? p.z : i + 1,
        freshness: pendingFreshness(),
      };
      if (p.symbol !== undefined) st.symbol = p.symbol;
      const dropUnverified = opts.live && p.figiOrigin !== "verified";
      if (p.figi !== undefined && !dropUnverified) {
        st.figi = p.figi;
        if (p.figiOrigin !== undefined) st.figiOrigin = p.figiOrigin;
      }
      if (p.exchange !== undefined) st.exchange = p.exchange;
      if (p.assetClass !== undefined) st.assetClass = p.assetClass;
      if (p.modifier !== undefined) st.modifier = p.modifier;
      if (p.functionTab !== undefined) st.functionTab = p.functionTab;
      return st;
    });
    // Unique ids even for hand-edited data. An id whose numeric suffix is not a small safe integer
    // (more than 9 digits) is re-keyed: a counter past 2^53 would stop advancing and repeat ids.
    const suffixOf = (id: string): number | undefined => {
      const digits = /(\d+)$/.exec(id)?.[1];
      if (digits === undefined) return 0;
      if (digits.length > MAX_ID_DIGITS) return undefined;
      return Number(digits);
    };
    for (const p of m.panelList) {
      const n = suffixOf(p.id);
      if (n !== undefined) maxSeq = Math.max(maxSeq, n);
    }
    const seen = new Set<string>();
    for (const p of m.panelList) {
      if (seen.has(p.id) || suffixOf(p.id) === undefined) {
        // maxSeq is above every accepted suffix, so the new id cannot collide.
        maxSeq += 1;
        p.id = `${m.idPrefix}panel-${maxSeq}`;
      }
      seen.add(p.id);
    }
    m.seq = maxSeq;
    m.isLocked = page.locked;
    m.snapOn = page.snap;
    m.zoomLevel = page.zoom;
    m.focusedId = m.getPanel(page.focusedId) !== undefined ? page.focusedId : m.panelList[m.panelList.length - 1]?.id;
    m.maximized = m.getPanel(page.maximizedId) !== undefined ? page.maximizedId : undefined;
    for (const p of m.panelList) {
      const identity = identityOf(p);
      if (p.group !== "None" && identity !== undefined && !m.groupSymbols.has(p.group)) {
        m.groupSymbols.set(p.group, identity);
      }
    }
    m.normalizeZ();
    return m;
  }
}
