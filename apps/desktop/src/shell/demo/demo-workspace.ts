// Deterministic demo workspace (`?demo=1`, SPEC-0020 §4.14): the prototype screens 00–03 rebuilt
// from catalog codes, px rects, link groups, freshness and display overrides. Demo only: memory
// persistence, frozen clock, connection "Demo". Never reads or writes the user's workspace.
import { resolveCommand } from "../../command-bar/catalog";
import { type FreshnessCode, type FreshnessMeta, pendingFreshness } from "../FreshnessBadge";
import type { DemoHeaderAction, DisplayOverride, LayoutManager, PanelSpec, PresetId, Rect, TickerGroup } from "../layout";
import type { WorkspaceModel } from "../workspace";

export const DEMO_FROZEN_UTC = "2026-12-07T15:45:01Z";

export interface DemoOptions {
  screen: "00" | "01" | "02" | "03";
  overlay?: "palette" | "picker";
  fn?: string;
  frozenWallClockUtc: "2026-12-07T15:45:01Z";
}

/** Parses `?demo=1[&screen=NN][&overlay=palette|picker][&fn=<line>]`; undefined without demo=1. */
export function parseDemoOptions(search: string): DemoOptions | undefined {
  const q = new URLSearchParams(search);
  if (q.get("demo") !== "1") return undefined;
  const screenRaw = q.get("screen");
  const screen = screenRaw === "00" || screenRaw === "02" || screenRaw === "03" ? screenRaw : "01";
  const out: DemoOptions = { screen, frozenWallClockUtc: DEMO_FROZEN_UTC };
  const overlay = q.get("overlay");
  if (overlay === "palette" || overlay === "picker") out.overlay = overlay;
  const fn = q.get("fn");
  if (fn !== null && fn.trim() !== "") out.fn = fn.trim();
  return out;
}

/**
 * Prototype codes that are not catalog codes yet: the demo opens the nearest catalog code and shows
 * the prototype chip through `displayOverride`. Drop a row once its code enters the catalog.
 */
export const DEMO_SUBSTITUTIONS: Readonly<Record<string, { readonly code: string; readonly reason: string }>> = {
  BAS: { code: "TAS", reason: "Broker activity summary arrives with SPEC-0011 A2; Time and sales is the nearest catalog code" },
  CRYP: { code: "QM", reason: "Crypto monitor arrives with SPEC-0011 A2; Quote monitor is the nearest catalog code" },
  GRID: { code: "GG", reason: "Chart grid arrives with SPEC-0011 A2; Composite graphs is the nearest catalog code" },
  AI: { code: "NASK", reason: "AI stays a display chip for the NASK copilot" },
};

export interface DemoPanel {
  /** Prototype chip (catalog code, alias or a DEMO_SUBSTITUTIONS key). */
  readonly chip: string;
  readonly rect: Rect;
  readonly title: string;
  readonly suffix?: string;
  readonly sec?: { readonly symbol: string; readonly exchange?: string; readonly cls: string };
  readonly group: TickerGroup;
  readonly fresh: FreshnessCode;
  readonly focused?: boolean;
  /** Header action of a function that is not in the catalog yet (prototype 02: ALRT from G). */
  readonly action?: DemoHeaderAction;
}

/** Screen 02 (P1b): the ALRT form became a popover opened from the G header's bell. */
export const DEMO_ALERT_ACTION: DemoHeaderAction = { icon: "bell", code: "ALRT", label: "New alert (ALRT)", title: "New price alert" };

const r = (x: number, y: number, w: number, h: number): Rect => ({ x, y, w, h });

/** screens/01-launchpad.html (1920×1080), z order = document order. */
export const SCREEN_01: readonly DemoPanel[] = [
  { chip: "G", rect: r(4, 4, 860, 400), title: "Graph", suffix: "Intraday bars with studies", sec: { symbol: "EURUSD", cls: "FX" }, group: "A", fresh: "A" },
  { chip: "N", rect: r(4, 408, 860, 290), title: "News feed", suffix: "North America equities", sec: { symbol: "AAPL", exchange: "US", cls: "EQ" }, group: "B", fresh: "A" },
  { chip: "BAS", rect: r(4, 702, 860, 294), title: "Broker activity summary", sec: { symbol: "WDOZ6", cls: "FUT" }, group: "A", fresh: "L" },
  { chip: "WEI", rect: r(868, 4, 600, 336), title: "World equity indices", group: "C", fresh: "A" },
  { chip: "CRYP", rect: r(868, 344, 600, 416), title: "Crypto monitor", sec: { symbol: "SNTL10", cls: "IDX" }, group: "C", fresh: "A", focused: true },
  { chip: "GLCO", rect: r(868, 764, 600, 232), title: "Global commodity prices", group: "D", fresh: "L" },
  { chip: "WL", rect: r(1472, 4, 444, 620), title: "Performance map", suffix: "US large caps", group: "C", fresh: "A" },
  { chip: "ECO", rect: r(1472, 628, 444, 368), title: "Economic calendar", group: "B", fresh: "*" },
];
export const SCREEN_01_WS: Rect = r(690, 228, 640, 120);

/** screens/02-launchpad-ultrawide.html (3440×1440), 12 panels (P1b). */
export const SCREEN_02: readonly DemoPanel[] = [
  { chip: "GRID", rect: r(4, 4, 1100, 1352), title: "Chart grid", suffix: "Cross-asset \u00b7 5 min", group: "A", fresh: "A" },
  { chip: "MOST", rect: r(1108, 4, 540, 900), title: "Most active", suffix: "Global", group: "A", fresh: "A", focused: true },
  { chip: "FX", rect: r(1108, 908, 540, 448), title: "FX cross rates", group: "B", fresh: "A" },
  { chip: "G", rect: r(1652, 4, 880, 560), title: "Graph", suffix: "Intraday bars with studies", sec: { symbol: "NVDA", exchange: "US", cls: "EQ" }, group: "A", fresh: "A", action: DEMO_ALERT_ACTION },
  { chip: "N", rect: r(1652, 568, 880, 400), title: "Intelligence feed", suffix: "Main \u00b7 66 items", group: "B", fresh: "A" },
  { chip: "HMAP", rect: r(1652, 972, 438, 384), title: "Market heatmap", suffix: "S&P 500 \u00b7 %Chg", group: "A", fresh: "A" },
  { chip: "ECO", rect: r(2094, 972, 438, 384), title: "Economic calendar", group: "B", fresh: "*" },
  { chip: "MOV", rect: r(2536, 4, 480, 900), title: "Market movers", suffix: "Since open", group: "C", fresh: "A" },
  { chip: "CRYP", rect: r(2536, 908, 480, 448), title: "Crypto monitor", sec: { symbol: "SNTL10", cls: "IDX" }, group: "C", fresh: "A" },
  { chip: "AI", rect: r(3020, 4, 416, 760), title: "Sentinel AI", suffix: "Markets assistant", group: "A", fresh: "A" },
  { chip: "WEI", rect: r(3020, 768, 416, 300), title: "World indices", group: "C", fresh: "A" },
  { chip: "GLCO", rect: r(3020, 1072, 416, 284), title: "Commodities", group: "D", fresh: "L" },
];

/** Status-bar demo constants of each prototype. */
export const DEMO_METRICS: Readonly<Record<DemoOptions["screen"], { rate: number; memMb: number }>> = {
  "00": { rate: 1284, memMb: 612 },
  "01": { rate: 1284, memMb: 612 },
  "02": { rate: 3912, memMb: 948 },
  "03": { rate: 1284, memMb: 612 },
};
export const DEMO_NOTIFICATIONS = 3;

const FRESH_OFFSET_MS: Readonly<Record<FreshnessCode, number>> = { A: 2_000, L: 5 * 60_000, S: 30 * 60_000, STALE: 30 * 60_000, "*": 12 * 3_600_000 };

/** Freshness through `normalizeFreshness`: updatedAtUtc = Date.now() − offset (letters only are visible). */
export function demoFreshness(code: FreshnessCode, nowMs: number = Date.now()): FreshnessMeta {
  return { code, sourceProvider: "demo", updatedAtUtc: new Date(nowMs - FRESH_OFFSET_MS[code]).toISOString() };
}

/** Opens one demo panel at its prototype rect; returns its id. */
export function openDemoPanel(layout: LayoutManager, p: DemoPanel): string | undefined {
  const sub = DEMO_SUBSTITUTIONS[p.chip];
  const cmd = resolveCommand(sub?.code ?? p.chip);
  if (cmd === undefined) return undefined;
  const spec: PanelSpec = { commandCode: cmd.code, invokedCode: sub === undefined ? p.chip : cmd.code, title: cmd.title, freshness: demoFreshness(p.fresh) };
  if (p.sec !== undefined && cmd.scope !== "global") {
    spec.symbol = p.sec.symbol;
    if (p.sec.exchange !== undefined) spec.exchange = p.sec.exchange;
  }
  const panel = layout.openPanel(spec, p.rect);
  if (panel === undefined) return undefined;
  const override: DisplayOverride = { title: p.title };
  if (sub !== undefined) override.chip = p.chip;
  if (p.suffix !== undefined) override.suffix = p.suffix;
  if (p.action !== undefined) override.action = p.action;
  if (p.sec !== undefined) override.sec = { text: p.sec.exchange !== undefined ? `${p.sec.symbol} ${p.sec.exchange}` : p.sec.symbol, cls: p.sec.cls };
  layout.setDisplayOverride(panel.id, override);
  // Groups are set after opening so a panel keeps its own prototype security text.
  if (p.group !== "None") layout.setGroup(panel.id, p.group);
  layout.setFreshness(panel.id, demoFreshness(p.fresh));
  return panel.id;
}

export interface DemoHost {
  readonly tabs: WorkspaceModel;
  executeInput(line: string, opts?: { target?: "current" | "new-tab" }): string | undefined;
}

function fillPage(layout: LayoutManager, preset: PresetId, panels: readonly DemoPanel[]): void {
  layout.setPreset(preset);
  layout.setSnap(true);
  let focus: string | undefined;
  for (const p of panels) {
    const id = openDemoPanel(layout, p);
    if (p.focused === true) focus = id;
  }
  if (focus !== undefined) layout.focus(focus);
}

function addPages(ws: WorkspaceModel, n: number): void {
  for (let i = 1; i < n; i += 1) ws.addPage();
  ws.activatePage(0);
}

/**
 * Builds the demo state for one screen. Returns the ids the shell needs for the overlays
 * (the GLCO panel whose Options menu is open on screen 01, the G panel whose ALRT popover is open
 * on screen 02).
 */
export function buildDemoWorkspace(host: DemoHost, demo: DemoOptions): { menuPanelId?: string; actionPanelId?: string } {
  const ws = host.tabs;
  const first = ws.activeTab;
  if (demo.fn !== undefined) {
    host.executeInput(demo.fn);
    const layout = ws.activePage.layout;
    const p = layout.panels[0];
    if (p !== undefined) {
      layout.setFreshness(p.id, demoFreshness("A"));
      layout.toggleMaximize(p.id);
    }
    return {};
  }
  const tabsAfter = (titles: readonly (readonly [string, string | undefined])[]): void => {
    for (const [title, chip] of titles) {
      const t = ws.newTab({ title });
      if (t !== undefined && chip !== undefined) ws.setTabChip(t.id, chip);
    }
  };
  switch (demo.screen) {
    case "00": {
      ws.renameTab(first.id, "Components");
      ws.setTabChip(first.id, "UI");
      tabsAfter([
        ["Launchpad: Credit PM", undefined],
        ["Macro", undefined],
      ]);
      const credit = ws.tabs[1];
      if (credit !== undefined) {
        ws.activateTab(credit.id);
        fillPage(ws.activePage.layout, "16:9", SCREEN_01.slice(0, 2));
      }
      ws.activateTab(first.id);
      return {};
    }
    case "02": {
      ws.renameTab(first.id, "Launchpad: Cross-asset");
      addPages(ws, 3);
      const layout = ws.activePage.layout;
      fillPage(layout, "32:9", SCREEN_02);
      tabsAfter([
        ["Launchpad: Credit PM", undefined],
        ["Macro", undefined],
        ["Brazil", "BR"],
        ["Crypto night desk", undefined],
      ]);
      const credit = ws.tabs[1];
      if (credit !== undefined) {
        ws.activateTab(credit.id);
        fillPage(ws.activePage.layout, "16:9", SCREEN_01.slice(0, 1));
      }
      ws.activateTab(first.id);
      const bell = layout.panels.find((p) => p.displayOverride?.action !== undefined);
      return bell === undefined ? {} : { actionPanelId: bell.id };
    }
    case "03": {
      ws.renameTab(first.id, "Launchpad: Credit PM");
      fillPage(ws.activePage.layout, "16:9", SCREEN_01);
      seedScreens(ws);
      tabsAfter([
        ["Macro", undefined],
        ["Brazil", "BR"],
      ]);
      ws.newTab();
      return {};
    }
    default: {
      ws.renameTab(first.id, "Launchpad: Credit PM");
      addPages(ws, 3);
      const layout = ws.activePage.layout;
      fillPage(layout, "16:9", SCREEN_01);
      const focusId = layout.focusedPanelId;
      const wsPanel = layout.openPanel({ commandCode: "WS", invokedCode: "WS", title: "Workspaces", freshness: pendingFreshness() }, SCREEN_01_WS);
      if (focusId !== undefined) layout.focus(focusId);
      void wsPanel;
      tabsAfter([
        ["Macro", undefined],
        ["Brazil", "BR"],
      ]);
      ws.activateTab(first.id);
      const glco = layout.panels.find((p) => p.commandCode === "GLCO");
      return glco === undefined || demo.overlay !== undefined ? {} : { menuPanelId: glco.id };
    }
  }
}

/** Saved screens of screens/03 (name, panel count, saved time relative to the frozen instant). */
export const DEMO_SCREENS: readonly (readonly [string, number, string])[] = [
  ["Launchpad: Credit PM", 9, "2026-12-07T15:41:00Z"],
  ["Macro morning", 7, "2026-12-07T12:58:00Z"],
  ["Brazil rates & FX", 11, "2026-12-04T22:12:00Z"],
  ["Crypto night desk", 6, "2026-12-04T04:40:00Z"],
  ["Portfolio review: Q4", 8, "2026-12-02T21:05:00Z"],
];

function seedScreens(ws: WorkspaceModel): void {
  const base = ws.activePage.layout.toPersisted();
  const list = [...DEMO_SCREENS].reverse();
  for (const [name] of list) ws.saveScreen(name);
  // Rewrite each snapshot's stamp and panel count to the prototype values (demo only).
  const screens = ws.screens as unknown as { name: string; savedAtUtc: string; page: typeof base }[];
  for (const s of screens) {
    const row = DEMO_SCREENS.find((d) => d[0] === s.name);
    if (row === undefined) continue;
    const panels = base.panels.slice(0, row[1]);
    while (panels.length < row[1]) panels.push(base.panels[panels.length % Math.max(1, base.panels.length)] as (typeof base.panels)[number]);
    (s as { savedAtUtc: string }).savedAtUtc = row[2];
    (s as { page: typeof base }).page = { ...base, panels };
  }
}
