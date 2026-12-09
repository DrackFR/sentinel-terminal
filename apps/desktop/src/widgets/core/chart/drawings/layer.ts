// Drawing layer of the chart (SPEC-0008 §4.4, §4.4.2): the 12-tool left toolbar, the drawing series
// primitive, pointer interaction, selection, the magnet, per-scope persistence (C4 or its fallback,
// 500 ms debounce) and drawing undo/redo. Implements the frozen contract of ./layer-types.ts.
import type { ISeriesApi, Logical, SeriesType } from "lightweight-charts";
import { TextInput, openPopover } from "../../../../ui";
import { getLogger } from "../../../../telemetry/logger";
import { type ChartInterval, type PriceAdjustmentMode, type ScopeClass, nominalStepSec } from "../core/types";
import { type ChartPalette, readChartFont } from "../theme";
import { type Interaction, type PointerMode, createInteraction } from "./interaction";
import type { DrawingLayer, DrawingLayerHost } from "./layer-types";
import {
  type BarIndex,
  type MagnetMode,
  type PlotBox,
  type ProjectedDrawing,
  createBarIndex,
  createDrawing,
  removeAll,
  removeAllStatement,
  removeDrawings,
  setAllLocked,
  setLocked,
} from "./model";
import { type DrawingSaver, createDrawingSaver } from "./persist";
import {
  type DrawingsPrimitiveController,
  type RenderFrame,
  TextMeasureCache,
  createDrawingsPrimitive,
  projectFrame,
} from "./primitive";
import { createToolbarView, type ToolbarView } from "./toolbar-view";
import { DRAWING_TOOLS, type ToolId, nextMagnetMode, resolveToolShortcut } from "./tools";
import type { Drawing, DrawingKind, DrawingStyle, Point } from "./types";
import { type UndoStack, beginDrag, createUndoStack } from "./undo";

const log = getLogger("widgets.core");

/** Longest text stored on a text drawing or price note. */
export const MAX_DRAWING_TEXT = 500;

/** Default style of a new drawing (colours are token names, resolved at paint time). */
export function defaultStyleOf(kind: DrawingKind): DrawingStyle {
  return { color: kind === "text" || kind === "price-note" ? "text" : "accent", width: 1, dash: "solid" };
}

/** Splits "Lead sentence. Continuation." into the Statement lead and rest. */
export function splitStatement(text: string): { lead: string; rest?: string } {
  const i = text.indexOf(". ");
  if (i < 0) return { lead: text };
  return { lead: text.slice(0, i + 1), rest: text.slice(i + 2) };
}

type Ctx = { readonly figi: string; readonly scope: ScopeClass; readonly mode: PriceAdjustmentMode };

const DRAWING_SUBTOOL_KIND: ReadonlyMap<string, DrawingKind> = new Map(
  DRAWING_TOOLS.flatMap((t) => t.subTools.flatMap((s) => ("kind" in s ? [[s.id, s.kind] as const] : []))),
);

function isEditableTarget(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  return t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement || t.isContentEditable;
}

export function createDrawingLayer(host: DrawingLayerHost): DrawingLayer {
  let ctx: Ctx | null = null;
  let loaded = false;
  let loadSeq = 0;
  let items: readonly Drawing[] = [];
  const stack: UndoStack = createUndoStack();
  let lastAvail = { u: false, r: false };
  let visible = true;
  let dirty = false;
  let disposed = false;
  let palette: ChartPalette = host.getPalette();
  let font = readFont();
  let hiddenAll = false;
  let magnet: MagnetMode = "off";
  let lastMagnetOn: MagnetMode = "weak";
  let activeTool: ToolId = "cursor";
  const currentSub: Partial<Record<ToolId, string>> = {};
  for (const t of DRAWING_TOOLS) if (t.shortcutSubTool !== null) currentSub[t.id] = t.shortcutSubTool;
  let idSeq = 0;
  let prompt: { close(): void } | null = null;
  let loading: Promise<void> = Promise.resolve();
  const cache = new TextMeasureCache();
  let biCache: { bars: unknown; interval: ChartInterval; bi: BarIndex } | null = null;
  /** The series the primitive is attached to (host.series until rebindSeries). */
  let series: ISeriesApi<SeriesType> = host.series;

  const saver: DrawingSaver = createDrawingSaver(host.store, {
    onStatement: (text) => {
      const s = splitStatement(text);
      host.statement(s.lead, s.rest);
    },
  });

  function readFont(): string {
    const f = readChartFont({ sizeVar: "--fs-data" });
    return `${f.fontSize ?? 11}px ${f.fontFamily ?? "sans-serif"}`;
  }

  const barIndex = (): BarIndex | null => {
    const bars = host.getBars();
    const interval = host.getInterval();
    if (biCache === null || biCache.bars !== bars || biCache.interval !== interval) {
      biCache = { bars, interval, bi: createBarIndex(bars.time, nominalStepSec(interval)) };
    }
    return biCache.bi.n === 0 ? null : biCache.bi;
  };

  const toX = (t: number): number | null => {
    const bi = barIndex();
    const l = bi === null ? null : bi.logicalOf(t);
    if (l === null || !Number.isFinite(l)) return null;
    return host.chart.timeScale().logicalToCoordinate(l as Logical);
  };
  const toY = (p: number): number | null => series.priceToCoordinate(p);
  const formatPrice = (p: number): string => {
    if (!Number.isFinite(p)) return "—";
    const s = series as unknown as { priceFormatter?: () => { format(v: number): string } };
    if (typeof s.priceFormatter === "function") {
      try {
        return s.priceFormatter().format(p);
      } catch {
        // fall through to two decimals
      }
    }
    return p.toFixed(2);
  };

  // -------------------------------------------------------------------------------------------
  // Primitive
  // -------------------------------------------------------------------------------------------

  let interaction: Interaction | null = null;

  const frame = (): RenderFrame | null => {
    if (ctx === null) return null;
    const ds = interaction?.draftState() ?? { draft: null, dots: [], boxZoom: null };
    const draftKind = ds.draft?.kind ?? "trend";
    return {
      items,
      draft: ds.draft,
      draftDots: ds.dots,
      draftColor: defaultStyleOf(draftKind).color,
      selectedId: interaction?.selected() ?? null,
      hiddenAll,
      palette,
      scope: ctx.scope,
      bi: barIndex(),
      boxZoom: ds.boxZoom,
      font,
      toX,
      toY,
      formatPrice,
    };
  };

  const prim: DrawingsPrimitiveController = createDrawingsPrimitive({
    frame,
    cache,
    hover: (x, y) => interaction?.hover(x, y) ?? null,
  });

  const redraw = (): void => {
    if (disposed) return;
    if (!visible) {
      dirty = true;
      return;
    }
    prim.requestUpdate();
  };

  const plotBox = (): PlotBox => {
    const s = prim.lastSize();
    if (s !== null && s.width > 0 && s.height > 0) return { w: s.width, h: s.height };
    const r = host.plotEl.getBoundingClientRect();
    const w = host.chart.timeScale().width();
    return { w: w > 0 ? w : r.width, h: r.height > 0 ? r.height : 0 };
  };

  const project = (list: readonly Drawing[]): readonly (ProjectedDrawing | null)[] =>
    projectFrame(list, { toX, toY, formatPrice, font }, plotBox(), cache);

  // -------------------------------------------------------------------------------------------
  // State changes
  // -------------------------------------------------------------------------------------------

  const history = (): void => {
    const u = stack.canUndo();
    const r = stack.canRedo();
    if (u === lastAvail.u && r === lastAvail.r) return;
    lastAvail = { u, r };
    host.onHistoryChange();
  };

  const save = (): void => {
    if (ctx === null || !loaded) return;
    saver.schedule({ v: 1, figi: ctx.figi, scope: ctx.scope, mode: ctx.mode, items });
  };

  let toolbar: ToolbarView | null = null;

  const updateToolbar = (): void => {
    toolbar?.update({
      activeTool,
      currentSub,
      magnet,
      lockedAll: items.length > 0 && items.every((d) => d.locked),
      hiddenAll,
      hasSelection: interaction?.selected() != null,
      hasItems: items.length > 0,
    });
  };

  const setItems = (next: readonly Drawing[], persist: boolean): void => {
    items = next;
    const sel = interaction?.selected() ?? null;
    if (sel !== null && !items.some((d) => d.id === sel)) interaction?.select(null);
    if (persist) save();
    updateToolbar();
    redraw();
  };

  /** One edit = one undo entry holding the items before it. */
  const edit = (next: readonly Drawing[]): void => {
    if (next === items) return;
    stack.push(items);
    setItems(next, true);
    history();
  };

  const newId = (): string => {
    let id: string;
    do {
      id = `dr-${Date.now().toString(36)}-${(idSeq++).toString(36)}`;
    } while (items.some((d) => d.id === id));
    return id;
  };

  const setMode = (tool: ToolId, mode: PointerMode): void => {
    activeTool = tool;
    interaction?.setMode(mode);
    updateToolbar();
  };

  const toolDone = (): void => setMode("cursor", { type: "cursor" });

  const create = (kind: DrawingKind, points: readonly Point[], text?: string): void => {
    let d: Drawing;
    try {
      d = createDrawing({
        id: newId(),
        kind,
        points,
        style: defaultStyleOf(kind),
        ...(text !== undefined ? { text } : {}),
      });
    } catch {
      log.warn("drawing rejected by the model", { kind, points: points.length });
      return;
    }
    hiddenAll = false;
    edit([...items, d]);
    interaction?.select(d.id);
    toolDone();
  };

  const closePrompt = (): void => {
    const p = prompt;
    prompt = null;
    p?.close();
  };

  const promptText = (kind: DrawingKind, points: readonly Point[], client: { x: number; y: number }): void => {
    closePrompt();
    const anchor = document.createElement("span");
    anchor.className = "dl-anchor";
    anchor.style.setProperty("left", `${Math.round(client.x)}px`);
    anchor.style.setProperty("top", `${Math.round(client.y)}px`);
    host.plotEl.append(anchor);
    let committed = false;
    let handle: { close(): void } | null = null;
    const input = TextInput({
      value: "",
      size: "sm",
      placeholder: kind === "text" ? "Text" : "Note (optional)",
      label: kind === "text" ? "Drawing text" : "Price note text",
      onCommit: (v) => {
        const text = v.trim().slice(0, MAX_DRAWING_TEXT);
        if (kind === "text" && text === "") return;
        committed = true;
        handle?.close();
        create(kind, points, text === "" ? undefined : text);
      },
      onCancel: () => handle?.close(),
    });
    const wrap = document.createElement("div");
    wrap.className = "dl-prompt";
    wrap.append(input.el);
    const h = openPopover(anchor, wrap, {
      placement: "below",
      width: 200,
      onClose: () => {
        input.destroy();
        anchor.remove();
        if (prompt === h) prompt = null;
        if (!committed) toolDone();
      },
    });
    handle = h;
    prompt = h;
    input.input.focus();
  };

  interaction = createInteraction({
    chart: host.chart,
    get series(): ISeriesApi<SeriesType> {
      return series;
    },
    plotEl: host.plotEl,
    ready: () => ctx !== null && loaded && !disposed,
    items: () => items,
    replace: (next, persist) => setItems(next, persist),
    dragStart: () => beginDrag(stack, items),
    dragEnd: (session, changed) => {
      session.end(items);
      if (changed) save();
      history();
    },
    commit: (kind, points, client) => {
      if (kind === "text" || kind === "price-note") promptText(kind, points, client);
      else create(kind, points);
    },
    toolDone,
    selectionChanged: () => updateToolbar(),
    redraw,
    barIndex,
    bars: () => host.getBars(),
    magnet: () => magnet,
    seriesKind: () => (host.getSeriesKind() === "value" ? "line" : "ohlc"),
    hiddenAll: () => hiddenAll,
    plotBox,
    project,
    styleOf: defaultStyleOf,
  });

  // -------------------------------------------------------------------------------------------
  // Tools and actions
  // -------------------------------------------------------------------------------------------

  const armSub = (tool: ToolId, subId: string): void => {
    const kind = DRAWING_SUBTOOL_KIND.get(subId);
    currentSub[tool] = subId;
    if (kind !== undefined) setMode(tool, { type: "place", kind });
  };

  const applyCursorSub = (subId: string): void => {
    currentSub.cursor = subId;
    const lines = subId === "cursor-cross";
    host.chart.applyOptions({ crosshair: { vertLine: { visible: lines }, horzLine: { visible: lines } } });
    setMode("cursor", { type: "cursor" });
  };

  const toggleLock = (): void => {
    const sel = interaction?.selected() ?? null;
    const target = sel === null ? undefined : items.find((d) => d.id === sel);
    if (target !== undefined) {
      const next = setLocked(target, !target.locked);
      edit(items.map((d) => (d === target ? next : d)));
      return;
    }
    if (items.length === 0) return;
    const allLocked = items.every((d) => d.locked);
    edit(setAllLocked(items, !allLocked));
  };

  const toggleHide = (): void => {
    hiddenAll = !hiddenAll;
    if (hiddenAll) {
      interaction?.cancel();
      interaction?.select(null);
    }
    updateToolbar();
    redraw();
  };

  /** Removes the selection; false when nothing is selected. */
  const removeSelected = (): boolean => {
    const sel = interaction?.selected() ?? null;
    if (sel === null) return false;
    const res = removeDrawings(items, [sel]);
    if (res.lockedKept > 0) {
      host.statement("This drawing is locked.", "Unlock it before removing it.");
      return true;
    }
    if (res.removed > 0) {
      interaction?.select(null);
      edit(res.items);
    }
    return true;
  };

  const removeEverything = (): void => {
    const res = removeAll(items);
    if (res.removed > 0) {
      interaction?.select(null);
      edit(res.items);
    }
    const st = removeAllStatement(res.lockedKept);
    if (st !== null) {
      const s = splitStatement(st);
      host.statement(s.lead, s.rest);
    }
  };

  const activate = (tool: ToolId): void => {
    switch (tool) {
      case "cursor":
        applyCursorSub(currentSub.cursor ?? "cursor-cross");
        return;
      case "zoom":
        setMode("zoom", { type: "zoom-box" });
        return;
      case "magnet":
        if (magnet === "off") magnet = lastMagnetOn;
        else {
          lastMagnetOn = magnet;
          magnet = "off";
        }
        updateToolbar();
        return;
      case "lock":
        toggleLock();
        return;
      case "hide":
        toggleHide();
        return;
      case "remove":
        toolbar?.openFlyout("remove");
        return;
      default: {
        if (activeTool === tool && interaction?.mode().type === "place") {
          toolDone();
          return;
        }
        const t = DRAWING_TOOLS.find((x) => x.id === tool);
        armSub(tool, currentSub[tool] ?? t?.shortcutSubTool ?? tool);
      }
    }
  };

  const choose = (tool: ToolId, subId: string): void => {
    switch (subId) {
      case "cursor-cross":
      case "cursor-dot":
      case "cursor-arrow":
        applyCursorSub(subId);
        return;
      case "zoom-box":
        currentSub.zoom = subId;
        setMode("zoom", { type: "zoom-box" });
        return;
      case "zoom-reset":
        host.zoomReset();
        return;
      case "magnet-off":
      case "magnet-weak":
      case "magnet-strong":
        magnet = subId.slice("magnet-".length) as MagnetMode;
        if (magnet !== "off") lastMagnetOn = magnet;
        updateToolbar();
        return;
      case "lock-toggle":
        toggleLock();
        return;
      case "hide-toggle":
        toggleHide();
        return;
      case "remove-selected":
        removeSelected();
        return;
      case "remove-all":
        toolbar?.confirmRemoveAll(removeEverything);
        return;
      default:
        armSub(tool, subId);
    }
  };

  toolbar = createToolbarView(host.toolbarEl, { activate, choose });
  updateToolbar();
  series.attachPrimitive(prim.primitive);

  // -------------------------------------------------------------------------------------------
  // Undo / redo / keys
  // -------------------------------------------------------------------------------------------

  const restore = (snapshot: readonly Drawing[]): void => {
    setItems(snapshot, true);
    history();
  };

  const undo = (): boolean => {
    if (disposed || !stack.canUndo()) return false;
    interaction?.cancel();
    const prev = stack.undo(items);
    if (prev === null) return false;
    restore(prev);
    return true;
  };

  const redo = (): boolean => {
    if (disposed || !stack.canRedo()) return false;
    interaction?.cancel();
    const next = stack.redo(items);
    if (next === null) return false;
    restore(next);
    return true;
  };

  const handleKey = (ev: KeyboardEvent): boolean => {
    const ix = interaction;
    if (disposed || ix === null || isEditableTarget(ev.target)) return false;
    const key = ev.key;
    const ctrl = ev.ctrlKey || ev.metaKey;
    if (ctrl && !ev.altKey) {
      const k = key.length === 1 ? key.toLowerCase() : key;
      if (k === "z" && !ev.shiftKey) return undo();
      if ((k === "z" && ev.shiftKey) || (k === "y" && !ev.shiftKey)) return redo();
      return false;
    }
    if (ctrl) return false;
    if (key === "Escape" || key === "Esc") {
      if (ev.altKey || ev.shiftKey) return false;
      // Consumed only while drawing (a placement, drag or box zoom, or an armed tool) or with a selection.
      if (ix.cancel()) {
        if (ix.mode().type !== "cursor") toolDone();
        return true;
      }
      if (ix.mode().type !== "cursor") {
        toolDone();
        return true;
      }
      if (ix.selected() !== null) {
        ix.select(null);
        return true;
      }
      return false;
    }
    const hit = resolveToolShortcut(ev);
    if (hit === null) return false;
    if (hit.subToolId === "remove-selected") return removeSelected();
    if (hit.subToolId === null) {
      // Alt+G: Off → Weak → Strong → Off.
      magnet = nextMagnetMode(magnet);
      if (magnet !== "off") lastMagnetOn = magnet;
      updateToolbar();
      return true;
    }
    if (hit.toolId === "cursor") applyCursorSub(hit.subToolId);
    else choose(hit.toolId, hit.subToolId);
    return true;
  };

  // -------------------------------------------------------------------------------------------
  // Contract
  // -------------------------------------------------------------------------------------------

  return {
    setContext(next): Promise<void> {
      if (disposed) return Promise.resolve();
      const same = ctx !== null && ctx.figi === next.figi && ctx.scope === next.scope && ctx.mode === next.mode;
      // Same set (e.g. D → W within scope D): keep it; a load still in flight is awaited.
      if (same) return loading;
      loading = load(next);
      return loading;
    },
    handleKey,
    undo,
    redo,
    setMagnet(mode: MagnetMode): void {
      magnet = mode;
      if (mode !== "off") lastMagnetOn = mode;
      updateToolbar();
    },
    canUndo: () => stack.canUndo(),
    canRedo: () => stack.canRedo(),
    repaint(): void {
      palette = host.getPalette();
      font = readFont();
      cache.clear();
      redraw();
    },
    setVisible(next: boolean): void {
      visible = next;
      if (next && dirty) {
        dirty = false;
        redraw();
      }
    },
    rebindSeries(next: ISeriesApi<SeriesType>): void {
      if (disposed || next === series) return;
      const prev = series;
      series = next;
      try {
        prev.detachPrimitive(prim.primitive);
      } catch {
        // The previous series may already be removed from the chart.
        log.warn("drawing primitive detach failed");
      }
      next.attachPrimitive(prim.primitive);
      cache.clear();
      redraw();
    },
    items: () => items,
    flush: () => saver.flush(),
    dispose(): void {
      if (disposed) return;
      interaction?.dispose();
      closePrompt();
      disposed = true;
      toolbar?.dispose();
      toolbar = null;
      saver.cancel();
      try {
        series.detachPrimitive(prim.primitive);
      } catch {
        log.warn("drawing primitive detach failed");
      }
    },
  };


  /** Flushes the previous set, clears both undo stacks, then loads `<FIGI>|<scope>|<mode>`. */
  async function load(next: Ctx): Promise<void> {
    interaction?.cancel();
    closePrompt();
    toolbar?.closeMenus();
    const flushing = saver.flush();
    ctx = { figi: next.figi, scope: next.scope, mode: next.mode };
    loaded = false;
    const seq = ++loadSeq;
    interaction?.select(null);
    cache.clear();
    stack.clear();
    history();
    setItems([], false);
    await flushing;
    const doc = await saver.load(next.figi, next.scope, next.mode);
    if (disposed || seq !== loadSeq) return;
    loaded = true;
    setItems(doc.items, false);
  }
}
