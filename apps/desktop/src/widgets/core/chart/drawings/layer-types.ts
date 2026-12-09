// Frozen contract between the chart widget (chart/widget.ts) and the drawing layer (drawings/layer.ts).
// The layer owns the 12-tool left toolbar, the drawing primitives (Lightweight Charts v5 series
// primitives, so snapshots include them), pointer interaction, selection, the magnet, per-scope
// persistence (C4 or its fallback) and drawing undo/redo (SPEC-0008 §4.4, §4.4.2).
import type { IChartApi, ISeriesApi, SeriesType } from "lightweight-charts";
import type { UserStateStore } from "../../../../registry/contracts";
import type { Bars, ChartInterval, PriceAdjustmentMode, ScopeClass } from "../core/types";
import type { ChartPalette } from "../theme";
import type { Drawing } from "./types";

export interface DrawingLayerHost {
  readonly chart: IChartApi;
  /** The main price series at creation; drawings attach to it as series primitives (a rebuilt
   *  series is handed over with DrawingLayer.rebindSeries). */
  readonly series: ISeriesApi<SeriesType>;
  /** The element over the plot that receives pointer events (the chart container). */
  readonly plotEl: HTMLElement;
  /** An empty 32px-wide vertical container the layer fills with the 12-tool toolbar. */
  readonly toolbarEl: HTMLElement;
  /** The bars currently displayed (after W/M resampling), ascending. */
  getBars(): Bars;
  getInterval(): ChartInterval;
  getPalette(): ChartPalette;
  /** "value" for Line/Area/Baseline (magnet snaps to the close only), else "ohlc". */
  getSeriesKind(): "ohlc" | "value";
  readonly store: UserStateStore;
  /** Shows an inline statement in the chart body (e.g. the 64 KB cap, "Remove all" locked count). */
  statement(lead: string, rest?: string): void;
  /** Called whenever undo/redo availability changes, so the top bar can enable its buttons. */
  onHistoryChange(): void;
  /** Tool 8 "Reset zoom". */
  zoomReset(): void;
}

export interface DrawingLayer {
  /** Loads the set of `<FIGI>|<scope>|<mode>` (flushing the previous one) and clears both undo stacks
   *  when the security or scope changes. */
  setContext(next: { figi: string; scope: ScopeClass; mode: PriceAdjustmentMode }): Promise<void>;
  /** Keyboard routing (§4.1, §4.4): returns true only when the event was consumed (tool shortcuts;
   *  Esc while drawing or with a selection; Delete/Backspace with a selection; Ctrl+Z / Ctrl+Shift+Z /
   *  Ctrl+Y when the relevant stack is non-empty). The caller then calls preventDefault and
   *  stopPropagation. */
  handleKey(ev: KeyboardEvent): boolean;
  /** Sets the magnet mode (tool 9); the widget applies the panel's "Magnet default" setting with it. */
  setMagnet(mode: "off" | "weak" | "strong"): void;
  undo(): boolean;
  redo(): boolean;
  canUndo(): boolean;
  canRedo(): boolean;
  /** Re-resolves token colours from host.getPalette() and requests a primitive redraw. */
  repaint(): void;
  setVisible(visible: boolean): void;
  /** The widget rebuilt its main series (chart type change): moves the drawing primitive from the
   *  previous series to `series` and keeps every other state (items, undo/redo stacks, magnet,
   *  hide-all, active tool, selection). Stacks are cleared only on a security or scope change. */
  rebindSeries(series: ISeriesApi<SeriesType>): void;
  items(): readonly Drawing[];
  /** Writes pending changes now (unmount). */
  flush(): Promise<void>;
  /** Detaches primitives, removes listeners and toolbar DOM. Does not flush. */
  dispose(): void;
}
