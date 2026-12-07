// Tiling layout model: grid-based panels, 16:9 / 32:9 presets, undo stack and
// ticker-group sync. Pure state (no DOM) so it is trivially testable and cheap
// to reflow.
import type { CanonicalIdentity } from "../registry/contracts";
import { type FreshnessMeta, normalizeFreshness, pendingFreshness } from "./FreshnessBadge";

export type TickerGroup = "A" | "B" | "C" | "None";
export const TICKER_GROUPS: readonly TickerGroup[] = ["A", "B", "C", "None"];

export type PresetId = "16:9" | "32:9";

export interface LayoutPreset {
  id: PresetId;
  label: string;
  cols: number;
  rows: number;
  maxPanels: number;
}

export const PRESETS: Readonly<Record<PresetId, LayoutPreset>> = {
  "16:9": { id: "16:9", label: "16:9 notebook", cols: 12, rows: 8, maxPanels: 6 },
  "32:9": { id: "32:9", label: "32:9 ultrawide", cols: 24, rows: 6, maxPanels: 12 },
};

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type Direction = "left" | "right" | "up" | "down";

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
  rect: Rect;
  freshness: FreshnessMeta;
}

/** Full data identity of a panel / ticker group (Rule D1). */
export interface PanelIdentity {
  readonly symbol: string;
  readonly figi: string;
  readonly exchange?: string;
  readonly assetClass?: string;
}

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
  parked: PanelState[];
  saved: [PresetId, [string, Rect][]][];
  focusedId: string | undefined;
  groupSymbols: [TickerGroup, PanelIdentity][];
}

const UNDO_LIMIT = 100;

function clonePanel(p: PanelState): PanelState {
  return { ...p, rect: { ...p.rect }, freshness: { ...p.freshness } };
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
  };
}

function overlaps(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

function overlapArea(a: Rect, b: Rect): number {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? w * h : 0;
}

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

type Listener = () => void;

export class LayoutManager {
  private presetId: PresetId;
  private panelList: PanelState[] = [];
  /** Panels not visible in the current preset (kept so preset round-trips never lose panels). */
  private parked: PanelState[] = [];
  /** Per-preset saved rectangles, keyed by panel id. */
  private saved = new Map<PresetId, Map<string, Rect>>();
  private focusedId: string | undefined;
  private groupSymbols = new Map<TickerGroup, PanelIdentity>();
  private undoStack: Snapshot[] = [];
  private redoStack: Snapshot[] = [];
  private listeners = new Set<Listener>();
  private seq = 0;

  constructor(presetId: PresetId = "32:9") {
    this.presetId = presetId;
  }

  // --- observation --------------------------------------------------------
  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private notify(): void {
    for (const l of this.listeners) {
      l();
    }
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

  get undoDepth(): number {
    return this.undoStack.length;
  }

  getPanel(id: string | undefined): PanelState | undefined {
    return id === undefined ? undefined : this.panelList.find((p) => p.id === id);
  }

  // --- undo ---------------------------------------------------------------
  private snapshot(): Snapshot {
    return {
      presetId: this.presetId,
      panels: this.panelList.map(clonePanel),
      parked: this.parked.map(clonePanel),
      saved: [...this.saved.entries()].map(([id, m]) => [id, [...m.entries()].map(([k, r]): [string, Rect] => [k, { ...r }])]),
      focusedId: this.focusedId,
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
   * Restores a snapshot (undo / redo). D5: freshness belongs to the live data identity,
   * never to the snapshot. A panel whose identity (command, symbol, FIGI, series/modifier)
   * matches the current one keeps its current badge; a changed or re-created identity
   * drops back to pending/STALE until its own subscription delivers a batch.
   */
  private restore(snap: Snapshot): void {
    const current = new Map<string, PanelState>();
    for (const p of [...this.panelList, ...this.parked]) {
      current.set(p.id, p);
    }
    const reconcile = (p: PanelState): PanelState => {
      const cur = current.get(p.id);
      p.freshness = cur !== undefined && identityKey(cur) === identityKey(p) ? { ...cur.freshness } : pendingFreshness();
      return p;
    };
    this.presetId = snap.presetId;
    this.panelList = snap.panels.map(reconcile);
    this.parked = snap.parked.map(reconcile);
    this.saved = new Map(snap.saved.map(([id, entries]) => [id, new Map(entries)]));
    this.focusedId = snap.focusedId;
    this.groupSymbols = new Map(snap.groupSymbols);
    this.notify();
  }

  /** Reverts the last panel close or tiling change. Returns false when nothing to undo. */
  undo(): boolean {
    const snap = this.undoStack.pop();
    if (snap === undefined) {
      return false;
    }
    LayoutManager.pushBounded(this.redoStack, this.snapshot());
    this.restore(snap);
    return true;
  }

  /** Re-applies the last undone change. Returns false when nothing to redo. */
  redo(): boolean {
    const snap = this.redoStack.pop();
    if (snap === undefined) {
      return false;
    }
    LayoutManager.pushBounded(this.undoStack, this.snapshot());
    this.restore(snap);
    return true;
  }

  get redoDepth(): number {
    return this.redoStack.length;
  }

  // --- panels -------------------------------------------------------------
  /** Opens a panel and re-tiles the workspace; evicts nothing: returns undefined when full. */
  openPanel(spec: PanelSpec): PanelState | undefined {
    if (this.panelList.length >= this.preset.maxPanels) {
      return undefined;
    }
    this.pushUndo();
    this.seq += 1;
    const group = spec.group ?? "None";
    const shared = group === "None" ? undefined : this.groupSymbols.get(group);
    const panel: PanelState = {
      id: `panel-${this.seq}`,
      commandCode: spec.commandCode,
      invokedCode: spec.invokedCode ?? spec.commandCode,
      title: spec.title,
      group,
      rect: { x: 0, y: 0, w: 1, h: 1 },
      freshness: normalizeFreshness(spec.freshness),
    };
    // A panel joining a group with a current identity adopts that full identity.
    const source = shared ?? spec;
    if (source.symbol !== undefined) {
      panel.symbol = source.symbol;
    }
    if (source.figi !== undefined) {
      panel.figi = source.figi;
    }
    if (source.exchange !== undefined) {
      panel.exchange = source.exchange;
    }
    if (source.assetClass !== undefined) {
      panel.assetClass = source.assetClass;
    }
    if (spec.modifier !== undefined) {
      panel.modifier = spec.modifier;
    }
    this.panelList.push(panel);
    this.retile();
    this.focusedId = panel.id;
    const identity = identityOf(panel);
    if (group !== "None" && identity !== undefined) {
      this.groupSymbols.set(group, identity);
      this.propagate(group, identity);
    }
    this.notify();
    return panel;
  }

  closePanel(id: string): boolean {
    const idx = this.panelList.findIndex((p) => p.id === id);
    if (idx < 0) {
      return false;
    }
    this.pushUndo();
    this.panelList.splice(idx, 1);
    this.retile();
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

  /** Moves focus (no undo entry: focus is not a layout change). */
  focus(id: string): boolean {
    if (this.focusedId === id || this.getPanel(id) === undefined) {
      return this.focusedId === id;
    }
    this.focusedId = id;
    this.notify();
    return true;
  }

  /** Tab / Shift+Tab focus cycling in reading order. */
  cycleFocus(delta: 1 | -1): string | undefined {
    const n = this.panelList.length;
    if (n === 0) {
      return undefined;
    }
    const idx = this.panelList.findIndex((p) => p.id === this.focusedId);
    const next = this.panelList[(idx + delta + n * 2) % n] as PanelState;
    this.focusedId = next.id;
    this.notify();
    return next.id;
  }

  /**
   * Switches preset. Each preset remembers its own layout: panels that do not fit
   * are parked (not dropped) and come back, with their saved rectangles, when
   * the user returns to a preset that can show them.
   */
  setPreset(id: PresetId): boolean {
    if (id === this.presetId) {
      return true;
    }
    this.pushUndo();
    this.saved.set(this.presetId, new Map(this.panelList.map((p) => [p.id, { ...p.rect }])));
    const seqOf = (p: PanelState): number => Number(p.id.slice(p.id.lastIndexOf("-") + 1));
    const everyone = [...this.panelList, ...this.parked].sort((a, b) => seqOf(a) - seqOf(b));
    this.presetId = id;
    const mine = this.saved.get(id);
    const placed = everyone.filter((p) => mine?.has(p.id) === true);
    const unplaced = everyone.filter((p) => mine?.has(p.id) !== true);
    const visible = [...placed, ...unplaced].slice(0, this.preset.maxPanels);
    visible.sort((a, b) => seqOf(a) - seqOf(b));
    const visibleIds = new Set(visible.map((p) => p.id));
    this.panelList = visible;
    this.parked = everyone.filter((p) => !visibleIds.has(p.id));
    if (visible.every((p) => mine?.has(p.id) === true)) {
      for (const p of visible) {
        p.rect = { ...(mine?.get(p.id) as Rect) };
      }
    } else {
      this.retile();
    }
    if (this.getPanel(this.focusedId) === undefined) {
      this.focusedId = this.panelList[0]?.id;
    }
    this.notify();
    return true;
  }

  /** Resets every panel to the preset's automatic tiling. */
  retile(): void {
    const rects = autoTile(this.panelList.length, this.preset.cols, this.preset.rows);
    this.panelList.forEach((p, i) => {
      p.rect = rects[i] as Rect;
    });
  }

  // --- move / resize ------------------------------------------------------
  private clampRect(r: Rect): Rect | undefined {
    const { cols, rows } = this.preset;
    if (r.w < 1 || r.h < 1 || r.x < 0 || r.y < 0 || r.x + r.w > cols || r.y + r.h > rows) {
      return undefined;
    }
    return r;
  }

  private collisions(rect: Rect, ignoreId: string): PanelState[] {
    return this.panelList.filter((p) => p.id !== ignoreId && overlaps(p.rect, rect));
  }

  private static delta(dir: Direction): [number, number] {
    switch (dir) {
      case "left":
        return [-1, 0];
      case "right":
        return [1, 0];
      case "up":
        return [0, -1];
      case "down":
        return [0, 1];
    }
  }

  /**
   * Shift+Arrow: move one cell. Ctrl+Shift+Arrow (`toEdge`): snap to the grid edge.
   * Bumping into another panel swaps their rectangles.
   */
  movePanel(id: string, dir: Direction, toEdge = false): boolean {
    const panel = this.getPanel(id);
    if (panel === undefined) {
      return false;
    }
    const [dx, dy] = LayoutManager.delta(dir);
    const { cols, rows } = this.preset;
    let target: Rect;
    if (toEdge) {
      target = { ...panel.rect };
      if (dx < 0) target.x = 0;
      if (dx > 0) target.x = cols - panel.rect.w;
      if (dy < 0) target.y = 0;
      if (dy > 0) target.y = rows - panel.rect.h;
    } else {
      target = { ...panel.rect, x: panel.rect.x + dx, y: panel.rect.y + dy };
    }
    if (this.clampRect(target) === undefined) {
      return false;
    }
    if (target.x === panel.rect.x && target.y === panel.rect.y) {
      return false;
    }
    const hits = this.collisions(target, id);
    if (hits.length === 0) {
      this.pushUndo();
      panel.rect = target;
      this.notify();
      return true;
    }
    const other = hits.reduce((best, p) => (overlapArea(p.rect, target) > overlapArea(best.rect, target) ? p : best));
    this.pushUndo();
    const mine = panel.rect;
    panel.rect = other.rect;
    other.rect = mine;
    this.notify();
    return true;
  }

  /**
   * Alt+Arrow: right/down grow, left/up shrink the panel by one cell.
   * Alt+Shift+Arrow (`toEdge`): expand toward that edge until blocked.
   */
  resizePanel(id: string, dir: Direction, toEdge = false): boolean {
    const panel = this.getPanel(id);
    if (panel === undefined) {
      return false;
    }
    const grow = (r: Rect): Rect => {
      switch (dir) {
        case "right":
          return { ...r, w: r.w + 1 };
        case "down":
          return { ...r, h: r.h + 1 };
        case "left":
          return { ...r, x: r.x - 1, w: r.w + 1 };
        case "up":
          return { ...r, y: r.y - 1, h: r.h + 1 };
      }
    };
    const shrink = (r: Rect): Rect => {
      switch (dir) {
        case "right":
          return { ...r, w: r.w - 1 };
        case "down":
          return { ...r, h: r.h - 1 };
        case "left":
          return { ...r, w: r.w - 1 };
        case "up":
          return { ...r, h: r.h - 1 };
      }
    };
    let next = { ...panel.rect };
    if (toEdge) {
      for (;;) {
        const cand = this.clampRect(grow(next));
        if (cand === undefined || this.collisions(cand, id).length > 0) {
          break;
        }
        next = cand;
      }
    } else if (dir === "right" || dir === "down") {
      const cand = this.clampRect(grow(next));
      if (cand !== undefined && this.collisions(cand, id).length === 0) {
        next = cand;
      }
    } else {
      const cand = this.clampRect(shrink(next));
      if (cand !== undefined) {
        next = cand;
      }
    }
    if (next.x === panel.rect.x && next.y === panel.rect.y && next.w === panel.rect.w && next.h === panel.rect.h) {
      return false;
    }
    this.pushUndo();
    panel.rect = next;
    this.notify();
    return true;
  }

  // --- ticker groups ------------------------------------------------------
  /**
   * Sets symbol, FIGI, exchange and asset class exactly from `identity` (an absent
   * optional field is deleted, so a navigated symbol never keeps the exchange / asset
   * class of the originally typed line). D5: a changed symbol or FIGI drops the old
   * badge back to pending/STALE.
   */
  private static applyIdentity(panel: PanelState, identity: PanelIdentity): void {
    const changed = panel.symbol !== identity.symbol || panel.figi !== identity.figi;
    panel.symbol = identity.symbol;
    panel.figi = identity.figi;
    if (identity.exchange !== undefined) {
      panel.exchange = identity.exchange;
    } else {
      delete panel.exchange;
    }
    if (identity.assetClass !== undefined) {
      panel.assetClass = identity.assetClass;
    } else {
      delete panel.assetClass;
    }
    if (changed) {
      panel.freshness = pendingFreshness();
    }
  }

  private propagate(group: TickerGroup, identity: PanelIdentity): void {
    if (group === "None") {
      return;
    }
    for (const p of [...this.panelList, ...this.parked]) {
      if (p.group === group) {
        LayoutManager.applyIdentity(p, identity);
      }
    }
  }

  /** Assigns a panel to group A/B/C/None. Joining a group adopts that group's current symbol. */
  setGroup(id: string, group: TickerGroup): boolean {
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
   * Changes a panel's symbol (navigation); propagates to every panel in the same non-None
   * group. A navigation carries no exchange or asset class, so both are cleared.
   */
  setSymbol(id: string, figi: string, symbol: string): boolean {
    const panel = this.getPanel(id);
    if (panel === undefined) {
      return false;
    }
    this.pushUndo();
    const identity: PanelIdentity = { symbol, figi };
    LayoutManager.applyIdentity(panel, identity);
    if (panel.group !== "None") {
      this.groupSymbols.set(panel.group, identity);
      this.propagate(panel.group, identity);
    }
    this.notify();
    return true;
  }

  /**
   * Applies a live identity resolution WITHOUT pushUndo() (the panel's opening already
   * pushed the only undo entry). No-op (false) if the panel is gone or its symbol changed
   * since the resolution started. Exchange / asset class fall back to the panel's typed
   * values when the identity omits them. A non-None group records and propagates it.
   */
  applyResolvedIdentity(panelId: string, expectedSymbol: string, identity: CanonicalIdentity): boolean {
    const panel = [...this.panelList, ...this.parked].find((p) => p.id === panelId);
    if (panel === undefined || panel.symbol !== expectedSymbol) {
      return false;
    }
    const exchange = identity.exchange ?? panel.exchange;
    const assetClass = identity.assetClass ?? panel.assetClass;
    const full: PanelIdentity = {
      symbol: identity.symbolDisplay,
      figi: identity.figi,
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

  setFreshness(id: string, meta: FreshnessMeta): void {
    const panel = this.getPanel(id);
    if (panel !== undefined) {
      panel.freshness = normalizeFreshness(meta);
      this.notify();
    }
  }
}
