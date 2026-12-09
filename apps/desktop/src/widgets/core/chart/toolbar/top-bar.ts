// Chart top bar (SPEC-0008 §4.4 "Top bar", 28 px PanelToolbar), left to right: interval Select (C2
// availability) · chart type Menu · "ƒx Indicators" · undo ↶ · redo ↷ · spacer · range Segmented ·
// adjustment Select · Save ▾ · fullscreen ⤢ · camera (Snapshot PNG). Composes the shared ui kit only.
import { Button, PanelToolbar, Segmented, Select, attachTooltip, icon, openMenu } from "../../../../ui";
import type { MenuItem } from "../../../../ui";
import type { ChartType } from "../core/series";
import { CHART_TYPES, CLOSE_ONLY_TOOLTIP, isCandleType } from "../core/series";
import type { ChartInterval, PriceAdjustmentMode } from "../core/types";
import { chartGlyph } from "./icons";

type MenuOptions = NonNullable<Parameters<typeof openMenu>[2]>;

export type ChartRange = "1D" | "5D" | "1M" | "3M" | "6M" | "YTD" | "1Y" | "5Y" | "MAX";
export const CHART_RANGES: readonly ChartRange[] = ["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y", "MAX"];

export const ADJUSTMENT_LABELS: Readonly<Record<PriceAdjustmentMode, string>> = {
  Raw: "Raw",
  SplitAdjusted: "Split adj.",
  TotalReturn: "Total return",
};
export const ADJUSTMENT_ORDER: readonly PriceAdjustmentMode[] = ["Raw", "SplitAdjusted", "TotalReturn"];

export const SAVE_MENU_LABELS = ["Save template", "Save template as…", "Load template", "Manage templates"] as const;

export interface TopBarState {
  readonly interval: ChartInterval;
  /** Intervals offered (C2 availability, §4.1). */
  readonly intervals: readonly ChartInterval[];
  readonly chartType: ChartType;
  /** Close-only series: candle types disabled with a tooltip (§4.4.1). */
  readonly closeOnly: boolean;
  readonly range: ChartRange;
  readonly adjustment: PriceAdjustmentMode;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** Name of the active template, if any ("Save template" overwrites it). */
  readonly templateName: string | null;
}

export interface TopBarActions {
  onInterval(interval: ChartInterval): void;
  onChartType(type: ChartType): void;
  /** Opens the searchable indicators menu anchored on the button. */
  onIndicators(anchor: HTMLElement): void;
  onUndo(): void;
  onRedo(): void;
  onRange(range: ChartRange): void;
  onAdjustment(mode: PriceAdjustmentMode): void;
  onSaveTemplate(anchor: HTMLElement): void;
  onSaveTemplateAs(anchor: HTMLElement): void;
  onLoadTemplate(anchor: HTMLElement): void;
  onManageTemplates(anchor: HTMLElement): void;
  onFullscreen(): void;
  onSnapshot(): void;
}

export interface TopBar {
  readonly el: HTMLElement;
  update(next: Partial<TopBarState>): void;
  /** Test/automation hooks. */
  readonly parts: {
    readonly interval: HTMLElement;
    readonly chartType: HTMLButtonElement;
    readonly indicators: HTMLButtonElement;
    readonly undo: HTMLButtonElement;
    readonly redo: HTMLButtonElement;
    readonly range: HTMLElement;
    readonly adjustment: HTMLElement;
    readonly save: HTMLButtonElement;
    readonly fullscreen: HTMLButtonElement;
    readonly snapshot: HTMLButtonElement;
  };
  destroy(): void;
}

export function intervalLabel(i: ChartInterval): string {
  return i;
}

/** Title-suffix interval label: D → "1D", W → "1W", M → "1M", intraday as typed ("5m"). */
export function intervalTitle(i: ChartInterval): string {
  return i === "D" ? "1D" : i === "W" ? "1W" : i === "M" ? "1M" : i;
}

export function chartTypeLabel(t: ChartType): string {
  return CHART_TYPES.find((c) => c.id === t)?.label ?? t;
}

function vsep(): HTMLElement {
  const s = document.createElement("span");
  s.className = "chart-topbar__sep";
  s.setAttribute("aria-hidden", "true");
  return s;
}

export function createTopBar(initial: TopBarState, actions: TopBarActions): TopBar {
  let st: TopBarState = { ...initial };
  const detach: (() => void)[] = [];
  let destroyed = false;
  // The one menu this bar has open (chart type or Save ▾): opening another closes it, destroy() closes
  // it, and its items do nothing once the bar is destroyed (the chart behind it may be gone).
  let menu: { close(): void } | null = null;
  const closeMenu = (): void => {
    const m = menu;
    menu = null;
    m?.close();
  };
  const showMenu = (anchor: HTMLElement, items: readonly MenuItem[], opts: MenuOptions): void => {
    closeMenu();
    if (destroyed) return;
    let h: { close(): void } | null = null;
    h = openMenu(anchor, items, {
      ...opts,
      onClose: () => {
        if (menu === h) menu = null;
      },
    });
    menu = h;
  };
  const guard = (fn: () => void): (() => void) => () => {
    if (!destroyed) fn();
  };

  const intervalOptions = (): { value: ChartInterval; label: string }[] => st.intervals.map((i) => ({ value: i, label: intervalLabel(i) }));
  const interval = Select<ChartInterval>({
    options: intervalOptions(),
    value: st.interval,
    label: "Interval",
    onChange: (v) => actions.onInterval(v),
  });
  interval.el.classList.add("ui-select--sm", "chart-topbar__interval");

  const typeBtn = Button({ label: chartTypeLabel(st.chartType), variant: "ghost", size: "sm", title: "Chart type", onClick: () => openTypeMenu() });
  typeBtn.el.classList.add("chart-topbar__type");
  const openTypeMenu = (): void => {
    const items: MenuItem[] = CHART_TYPES.map((c) => {
      const disabled = st.closeOnly && isCandleType(c.id);
      return {
        id: c.id,
        label: c.label,
        checked: c.id === st.chartType,
        ...(disabled ? { disabled: true, disabledReason: CLOSE_ONLY_TOOLTIP } : {}),
        onSelect: guard(() => actions.onChartType(c.id)),
      };
    });
    showMenu(typeBtn.el, items, { focusId: st.chartType });
  };

  const indBtn = Button({ label: "ƒx Indicators", variant: "ghost", size: "sm", title: "Indicators", onClick: () => actions.onIndicators(indBtn.el) });
  indBtn.el.classList.add("chart-topbar__indicators");

  const undo = Button({ label: "Undo drawing", icon: "undo", iconOnly: true, variant: "ghost", size: "sm", disabled: !st.canUndo, onClick: () => actions.onUndo() });
  const redo = Button({ label: "Redo drawing", icon: "redo", iconOnly: true, variant: "ghost", size: "sm", disabled: !st.canRedo, onClick: () => actions.onRedo() });
  detach.push(attachTooltip(undo.el, "Undo drawing (Ctrl+Z)"), attachTooltip(redo.el, "Redo drawing (Ctrl+Shift+Z)"));

  const range = Segmented({ items: CHART_RANGES.map((r) => ({ id: r, label: r })), activeId: st.range, size: "sm", onSelect: (id) => actions.onRange(id as ChartRange) });
  range.el.classList.add("chart-topbar__range");
  range.el.setAttribute("aria-label", "Range");

  const adjustment = Select<PriceAdjustmentMode>({
    options: ADJUSTMENT_ORDER.map((m) => ({ value: m, label: ADJUSTMENT_LABELS[m] })),
    value: st.adjustment,
    label: "Price adjustment",
    onChange: (v) => actions.onAdjustment(v),
  });
  adjustment.el.classList.add("ui-select--sm", "chart-topbar__adjustment");

  const save = Button({ label: "Save", variant: "ghost", size: "sm", title: "Templates", onClick: () => openSaveMenu() });
  save.el.append(icon("chevron-down", 10));
  save.el.classList.add("chart-topbar__save");
  const openSaveMenu = (): void => {
    const [saveL, saveAsL, loadL, manageL] = SAVE_MENU_LABELS;
    showMenu(save.el, [
      { id: "save", label: saveL, onSelect: guard(() => actions.onSaveTemplate(save.el)) },
      { id: "save-as", label: saveAsL, onSelect: guard(() => actions.onSaveTemplateAs(save.el)) },
      { separator: true },
      { id: "load", label: loadL, onSelect: guard(() => actions.onLoadTemplate(save.el)) },
      { id: "manage", label: manageL, onSelect: guard(() => actions.onManageTemplates(save.el)) },
    ], { align: "end" });
  };

  const full = Button({ label: "Fullscreen", iconOnly: true, variant: "ghost", size: "sm", onClick: () => actions.onFullscreen() });
  full.el.append(chartGlyph("fullscreen"));
  const snap = Button({ label: "Snapshot PNG", iconOnly: true, variant: "ghost", size: "sm", onClick: () => actions.onSnapshot() });
  snap.el.append(chartGlyph("camera"));
  detach.push(attachTooltip(full.el, "Fullscreen"), attachTooltip(snap.el, "Snapshot PNG (Alt+S)"));

  const bar = PanelToolbar({
    left: [interval.el, vsep(), typeBtn.el, vsep(), indBtn.el, vsep(), undo.el, redo.el],
    right: [range.el, vsep(), adjustment.el, save.el, vsep(), full.el, snap.el],
  });
  bar.el.classList.add("chart-topbar");

  return {
    el: bar.el,
    parts: {
      interval: interval.el,
      chartType: typeBtn.el,
      indicators: indBtn.el,
      undo: undo.el,
      redo: redo.el,
      range: range.el,
      adjustment: adjustment.el,
      save: save.el,
      fullscreen: full.el,
      snapshot: snap.el,
    },
    update(next) {
      const prev = st;
      st = { ...st, ...next };
      if (next.intervals !== undefined || next.interval !== undefined) interval.update({ options: intervalOptions(), value: st.interval });
      if (next.chartType !== undefined && next.chartType !== prev.chartType) typeBtn.update({ label: chartTypeLabel(st.chartType) });
      if (next.canUndo !== undefined) undo.update({ disabled: !st.canUndo });
      if (next.canRedo !== undefined) redo.update({ disabled: !st.canRedo });
      if (next.range !== undefined && next.range !== prev.range) range.update({ activeId: st.range });
      if (next.adjustment !== undefined) adjustment.update({ value: st.adjustment });
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      closeMenu();
      for (const d of detach.splice(0)) d();
      for (const c of [interval, typeBtn, indBtn, undo, redo, range, adjustment, save, full, snap]) c.destroy();
      bar.destroy();
    },
  };
}
