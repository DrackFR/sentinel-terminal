// MECO / ECO — Macro economics (vertical slice 3, brief §1). Toolbar: region `BR | US`, as-of
// date (default now: D3 at work, a past date shows what Sentinel knew then), refresh (`force`),
// `Monitor | Expectations` (Expectations is BR only). Monitor: one `DataTable` row per closed
// catalog series (Indicator · Period · Actual · Prior · Δ · Released · Rev · Age); the detail pane
// charts the selected series as of the chosen date (1Y/5Y/Max, Lightweight Charts line) next to
// the revisions of its latest period. Expectations: the BCB Focus annual medians (IPCA, GDP,
// USD/BRL, Selic, IGP-M × Y..Y+2) with the median four weeks earlier; a row charts its trajectory.
// Every read carries `asOfUtc` (D3); data comes through the DataHub client only (S4).
import "../macro.css";
import type { WidgetMountContext } from "../../../registry/contracts";
import { Button, DataTable, EmptyState, PanelToolbar, Segmented, Statement, TextInput, attachTooltip, getPanelHost } from "../../../ui";
import type { Column, PanelHelp } from "../../../ui";
import { h } from "../../../ui/types";
import { getLogger } from "../../../telemetry/logger";
import { isDemoFrozen } from "../../core/data/demo-hub";
import { type HostSyncResult, syncMacro } from "../../core/data/host-sync";
import type { FreshnessMeta } from "../../core/data/types";
import { createMacroLineChart, type LinePoint, type MacroLineChart } from "../line-chart";
import {
  CHART_RANGES,
  FRED_NOTICE,
  SOURCE_TZ,
  type CatalogSeries,
  type ChartRange,
  type FocusCell,
  type MacroCatalog,
  type MonitorLine,
  type Region,
  type VintageRow,
  applyTransform,
  decodeMonitor,
  decodeSeries,
  decodeVintages,
  errorKind,
  fmtDelta,
  fmtInstant,
  fmtPeriod,
  fmtValue,
  focusCell,
  focusSeriesId,
  focusYears,
  isFredSeries,
  isNotReady,
  isoDate,
  loadCatalog,
  monitorLines,
  monitorQuery,
  pitQuery,
  rangeStart,
  releasedText,
  revMarker,
  vintagesQuery,
} from "../model";

const log = getLogger("widgets.macro");

export const MECO_HELP: PanelHelp = {
  summary: "Macro indicators for Brazil (IBGE, BCB) and the US (FRED, with your key), as Sentinel knew them at the as-of date.",
  sections: [
    { title: "As of", body: "Pick a past date to see only what was known then: values, revisions and the chart never use later data." },
    { title: "Released", body: "The official release time when the source publishes one; ≤ marks the moment Sentinel first captured the value." },
    { title: "Rev", body: "First print, or how many times the value of the latest period was revised. A re-capture of the same value is not a revision." },
    { title: "Expectations", body: "BCB Focus survey medians for the current and next two years, with the median four weeks earlier." },
  ],
};

export const LOADING_LEAD = "Loading macro data.";
export const SYNCING_LEAD = "Fetching macro data.";
export const SYNCING_REST = "The data host is syncing this region's indicators.";
export const NOT_SYNCED_LEAD = "Not synced yet.";
export const NOT_SYNCED_REST = "Indicators appear after the first macro sync.";
export const BEFORE_FIRST_LEAD = "Nothing known to Sentinel at this date";
export const OFFLINE_LEAD = "Data host offline.";
export const OFFLINE_REST = "Macro data needs the data host.";
export const US_NOT_YET_LEAD = "US macro data is not available yet.";
export const US_NOT_YET_REST = "It will use your own FRED API key, added in KEYS.";
export const DEMO_LEAD = "Demo workspace.";
export const DEMO_REST = "Macro data comes from the data host; open ECO BR in the app.";
export const NO_FOCUS_LEAD = "No Focus survey known at this date.";
export const NO_FOCUS_REST = "Expectations appear after the first BR macro sync.";

export type MecoTab = "monitor" | "expectations";

export interface MecoHandle {
  unmount(): void;
  setVisible(visible: boolean): void;
  /** Settles after the first read and the host sync (and its re-read). */
  readonly ready: Promise<void>;
  /** Settles after the reads started so far (tests). */
  idle(): Promise<void>;
}

/** The as-of instant of a picked date: the end of that day in the region's source time zone. */
export function asOfForDate(date: string, region: Region): string {
  const [y, m, d] = date.split("-").map(Number) as [number, number, number];
  const guess = Date.UTC(y, m - 1, d, 23, 59, 59, 999);
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: SOURCE_TZ[region],
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "numeric",
    minute: "numeric",
    second: "numeric",
    hourCycle: "h23",
  }).formatToParts(new Date(guess));
  const get = (t: string): number => Number(parts.find((p) => p.type === t)?.value ?? "0");
  const wall = Date.UTC(get("year"), get("month") - 1, get("day"), get("hour"), get("minute"), get("second"), 999);
  return new Date(guess - (wall - guess)).toISOString();
}

/** Compact age of `knownAt` at `asOf`: `5m`, `3h`, `4d`, `2mo`, `1y`. */
export function ageText(knownAt: number, asOf: number): string {
  const s = Math.max(0, asOf - knownAt) / 1000;
  if (s < 3600) return `${Math.max(1, Math.round(s / 60))}m`;
  if (s < 86_400) return `${Math.round(s / 3600)}h`;
  if (s < 60 * 86_400) return `${Math.round(s / 86_400)}d`;
  if (s < 365 * 86_400) return `${Math.round(s / (30 * 86_400))}mo`;
  return `${Math.round(s / (365 * 86_400))}y`;
}

type RevRow = VintageRow & { readonly delta: number | null };
type FocusRow = FocusCell & { readonly label: string; readonly unit: string };

export function mountMeco(container: HTMLElement, ctx: WidgetMountContext): MecoHandle {
  const host = getPanelHost(container);
  host?.setHelp(MECO_HELP);
  const hub = ctx.dataHub;
  const root = h("div", "macro meco");
  container.append(root);

  let disposed = false;
  // FOCUS (markets batch D) is the BCB Focus screen: MECO opened on BR Expectations.
  const focusScreen = ctx.invokedCode?.toUpperCase() === "FOCUS";
  let region: Region = !focusScreen && ctx.modifier?.toUpperCase() === "US" ? "US" : "BR";
  let tab: MecoTab = focusScreen ? "expectations" : "monitor";
  /** `null` = now. */
  let asOfDate: string | null = null;
  let range: ChartRange = "5Y";
  let catalog: MacroCatalog | null = null;
  let lines: MonitorLine[] = [];
  let selected: string | null = null;
  let readErr: unknown = null;
  let loaded = false;
  let syncing = false;
  let syncFail: Extract<HostSyncResult, { kind: "error" }> | null = null;
  /** The earliest first print Sentinel holds now (the "before the first capture" statement). */
  let firstCapture: number | null = null;
  let focusCells: FocusCell[] = [];
  let focusSel: string | null = null;
  let seq = 0;
  let reportedKey = "";
  let busy = 0;
  const pending = new Set<Promise<unknown>>();
  const track = <T>(p: Promise<T>): Promise<T> => {
    pending.add(p);
    void p.finally(() => pending.delete(p)).catch(() => undefined);
    return p;
  };
  const parts: { destroy(): void }[] = [];
  const setBusy = (d: number): void => {
    busy += d;
    host?.setBusy(busy > 0);
  };
  const asOfUtc = (): string => (asOfDate === null ? new Date().toISOString() : asOfForDate(asOfDate, region));
  const asOfMs = (): number => Date.parse(asOfUtc());
  const tz = (): string => SOURCE_TZ[region];

  // ------------------------------------------------------------------ toolbar

  const segTab = Segmented({
    items: [
      { id: "monitor", label: "Monitor" },
      { id: "expectations", label: "Expectations" },
    ],
    activeId: tab,
    size: "sm",
    onSelect: (id) => {
      if (id === "expectations" && region !== "BR") {
        segTab.update({ activeId: "monitor" });
        return;
      }
      tab = id === "expectations" ? "expectations" : "monitor";
      void track(read());
    },
  });
  segTab.el.dataset["role"] = "tab";
  const segRegion = Segmented({
    items: [
      { id: "BR", label: "BR" },
      { id: "US", label: "US" },
    ],
    activeId: region,
    size: "sm",
    onSelect: (id) => {
      region = id === "US" ? "US" : "BR";
      if (region === "US" && tab === "expectations") {
        tab = "monitor";
        segTab.update({ activeId: tab });
      }
      selected = null;
      syncFail = null;
      firstCapture = null;
      loaded = false;
      void track(refresh(false));
    },
  });
  segRegion.el.dataset["role"] = "region";
  const asOfLabel = h("span", "macro__lbl", "As of");
  const asOfInput = TextInput({
    value: "",
    size: "sm",
    kind: "date",
    placeholder: "Now",
    label: "As of date",
    onCommit: (v) => setAsOf(v.trim() === "" ? null : v.trim()),
  });
  asOfInput.el.dataset["role"] = "as-of";
  const nowBtn = Button({ label: "Now", variant: "ghost", size: "sm", onClick: () => setAsOf(null) });
  const refreshBtn = Button({ label: "Refresh", icon: "refresh", iconOnly: true, variant: "ghost", size: "sm", title: "Refresh from the source", onClick: () => void track(refresh(true)) });
  refreshBtn.el.dataset["role"] = "refresh";
  const toolbar = PanelToolbar({ left: [segRegion.el, segTab.el, asOfLabel, asOfInput.el, nowBtn.el], right: [refreshBtn.el] });
  parts.push(segRegion, segTab, asOfInput, nowBtn, refreshBtn, toolbar);

  const note = h("div", "macro__note");
  note.hidden = true;
  const body = h("div", "macro__body");
  const footer = h("div", "macro__notice", FRED_NOTICE);
  footer.hidden = true;
  footer.dataset["role"] = "fred-notice";
  root.append(toolbar.el, note, body, footer);

  /** `null` or a date from today on means now (an as-of is never in the future). */
  function setAsOf(date: string | null): void {
    const today = isoDate(Date.now());
    const next = date === null || date >= today || !/^\d{4}-\d{2}-\d{2}$/.test(date) ? null : date;
    asOfInput.update({ value: next ?? "" });
    root.dataset["asOf"] = next ?? "now";
    if (next === asOfDate) return;
    asOfDate = next;
    firstCapture = null;
    void track(read());
  }

  // ------------------------------------------------------------------ body parts

  const tips = new Map<HTMLElement, () => void>();
  let sweepQueued = false;
  const tip = (el: HTMLElement, text: string): void => {
    el.dataset["tip"] = text;
    tips.set(el, attachTooltip(el, text));
    if (sweepQueued) return;
    sweepQueued = true;
    queueMicrotask(() => {
      sweepQueued = false;
      for (const [e, off] of tips) {
        if (!e.isConnected) {
          off();
          tips.delete(e);
        }
      }
    });
  };
  let mainParts: { destroy(): void }[] = [];
  let chart: MacroLineChart | null = null;
  let monitorGrid: ReturnType<typeof DataTable<MonitorLine>> | null = null;
  let revGrid: ReturnType<typeof DataTable<RevRow>> | null = null;
  let focusGrid: ReturnType<typeof DataTable<FocusRow>> | null = null;
  let noteSt: { destroy(): void } | null = null;
  const clearBody = (): void => {
    for (const off of tips.values()) off();
    tips.clear();
    for (const p of mainParts) p.destroy();
    mainParts = [];
    monitorGrid?.destroy();
    monitorGrid = null;
    revGrid?.destroy();
    revGrid = null;
    focusGrid?.destroy();
    focusGrid = null;
    chart?.destroy();
    chart = null;
    body.replaceChildren();
  };
  const showEmpty = (state: string, lead: string, rest: string, actions?: { label: string; onClick: () => void }[]): void => {
    clearBody();
    const st = EmptyState({ lead, rest, ...(actions !== undefined ? { actions } : {}) });
    mainParts.push(st);
    body.append(st.el);
    root.dataset["state"] = state;
  };
  const setNote = (lead: string | null, rest = ""): void => {
    noteSt?.destroy();
    noteSt = null;
    note.hidden = lead === null;
    if (lead === null) return;
    const st = Statement({ lead, rest, size: "sm" });
    noteSt = st;
    note.replaceChildren(st.el);
  };
  /** The FRED® notice shows only while a FRED row is visible (brief §1). */
  const setFooter = (visibleIds: readonly string[]): void => {
    footer.hidden = !visibleIds.some(isFredSeries);
  };

  const reportFreshness = (knownAt: number): void => {
    const meta: FreshnessMeta = { code: "*", sourceProvider: region === "BR" ? "bcb+ibge" : "fred_alfred", updatedAtUtc: new Date(knownAt).toISOString() };
    const key = `${meta.sourceProvider}|${meta.updatedAtUtc}`;
    if (key === reportedKey) return;
    reportedKey = key;
    ctx.onFreshnessChange(meta);
  };

  // ------------------------------------------------------------------ monitor

  const monitorColumns = (): Column<MonitorLine>[] => {
    const now = asOfMs();
    const delta = (l: MonitorLine): number | null => (l.latest !== null && l.prior !== null ? l.latest.value - l.prior.value : null);
    return [
      { id: "ind", header: "Indicator", width: "minmax(120px, 1.6fr)", value: (l) => l.series.label, render: (l) => h("span", "macro__ind", l.series.label) },
      { id: "period", header: "Period", width: "minmax(64px, 0.8fr)", value: (l) => l.latest?.date ?? null, render: (l) => h("span", "macro__dim", l.latest === null ? "—" : fmtPeriod(l.latest.date, l.series.frequency)) },
      {
        id: "actual",
        header: "Actual",
        align: "right",
        width: "minmax(64px, 0.8fr)",
        value: (l) => l.latest?.value ?? null,
        render: (l) => {
          const el = h("span", `macro__v${l.latest?.preliminary === true ? " is-prelim" : ""}`, fmtValue(l.latest?.value ?? null, l.series.unit));
          if (l.latest !== null) tip(el, `${l.series.label}, ${l.series.unit}${l.latest.preliminary ? " (preliminary)" : ""} · vintage ${l.latest.vintageId}`);
          return el;
        },
      },
      { id: "prior", header: "Prior", align: "right", width: "minmax(64px, 0.8fr)", value: (l) => l.prior?.value ?? null, render: (l) => h("span", "macro__dim", fmtValue(l.prior?.value ?? null, l.series.unit)) },
      {
        id: "delta",
        header: "Δ",
        align: "right",
        width: "minmax(56px, 0.7fr)",
        value: delta,
        // No colour class: the cell takes the Δ tone.
        render: (l) => h("span", "macro__delta", fmtDelta(delta(l), l.series.unit)),
        tone: (l) => {
          const d = delta(l);
          return d === null || d === 0 ? "neutral" : d > 0 ? "up" : "down";
        },
      },
      {
        id: "released",
        header: "Released",
        width: "minmax(96px, 1fr)",
        value: (l) => l.latest?.firstKnownAt ?? null,
        render: (l) => {
          if (l.latest === null) return h("span", "macro__dim", "—");
          const r = releasedText(l.latest.firstKnownAt, l.latest.firstVintageId, tz(), now);
          const el = h("span", `macro__rel is-${r.basis}`, r.text);
          el.dataset["basis"] = r.basis;
          tip(el, r.tip);
          return el;
        },
      },
      {
        id: "rev",
        header: "Rev",
        width: "minmax(72px, 0.8fr)",
        value: (l) => l.latest?.revisions ?? null,
        render: (l) => h("span", `macro__rev${(l.latest?.revisions ?? 0) > 0 ? " is-revised" : ""}`, l.latest === null ? "—" : revMarker(l.latest.revisions)),
      },
      {
        id: "age",
        header: "Age",
        align: "right",
        width: "minmax(40px, 0.5fr)",
        value: (l) => l.latest?.knownAt ?? null,
        render: (l) => {
          if (l.latest === null) return h("span", "macro__dim", "—");
          const el = h("span", "macro__dim", ageText(l.latest.knownAt, now));
          tip(el, `Last update known at ${fmtInstant(l.latest.knownAt, tz(), now)}`);
          return el;
        },
      },
    ];
  };

  const detailHead = h("div", "macro__dhead");
  const revHead = h("div", "macro__dhead", "Revisions");
  const revHost = h("div", "macro__rev-host");
  const segRange = Segmented({
    items: CHART_RANGES.map((r) => ({ id: r, label: r === "MAX" ? "Max" : r })),
    activeId: range,
    size: "sm",
    onSelect: (id) => {
      range = id as ChartRange;
      void track(readDetail());
    },
  });
  segRange.el.dataset["role"] = "range";
  parts.push(segRange);

  function renderMonitor(): void {
    const visible = lines.filter((l) => l.latest !== null);
    if (visible.length === 0) {
      renderEmpty();
      return;
    }
    setFooter(visible.map((l) => l.series.seriesId));
    if (selected === null || !visible.some((l) => l.series.seriesId === selected)) selected = visible[0]?.series.seriesId ?? null;
    if (monitorGrid === null) {
      clearBody();
      monitorGrid = DataTable<MonitorLine>({
        columns: monitorColumns(),
        rows: lines,
        rowKey: (l) => l.series.seriesId,
        size: "xs",
        ...(selected !== null ? { selectedKey: selected } : {}),
        onSelect: (key) => {
          selected = key;
          monitorGrid?.update({ selectedKey: key });
          void track(readDetail());
        },
      });
      const top = h("div", "macro__top");
      top.append(monitorGrid.el);
      const detail = h("div", "macro__detail");
      const left = h("div", "macro__chart-col");
      const headRow = h("div", "macro__dhead-row");
      headRow.append(detailHead, segRange.el);
      chart = createMacroLineChart();
      left.append(headRow, chart.el);
      const right = h("div", "macro__rev-col");
      revHost.replaceChildren();
      right.append(revHead, revHost);
      detail.append(left, right);
      body.append(top, detail);
      root.dataset["state"] = "monitor";
    } else {
      monitorGrid.update({ columns: monitorColumns(), rows: lines, ...(selected !== null ? { selectedKey: selected } : {}) });
    }
    void track(readDetail());
  }

  async function readDetail(): Promise<void> {
    const id = selected;
    const line = lines.find((l) => l.series.seriesId === id);
    if (disposed || id === null || line === undefined || line.latest === null) return;
    const my = seq;
    const asOf = asOfUtc();
    const s = line.series;
    detailHead.textContent = `${s.label} · ${s.transform === "level" ? s.unit : s.transform === "yoy_percent" ? "y/y %" : "change"}`;
    const period = isoDate(line.latest.date);
    setBusy(1);
    try {
      const [pitBuf, vinBuf] = await Promise.all([
        hub.queryArrowBatch(pitQuery(id, rangeStart(range, Date.parse(asOf), s.transform), asOf)),
        hub.queryArrowBatch(vintagesQuery(id, period, period, asOf)),
      ]);
      if (disposed || my !== seq || selected !== id) return;
      const pts = decodeSeries(pitBuf);
      const shown = applyTransform(pts, s.transform, s.frequency);
      const idx = new Map(pts.dates.map((d, i) => [d, i]));
      const chartPts: LinePoint[] = shown.dates.map((d, i) => {
        const j = idx.get(d) ?? 0;
        return { date: d, value: shown.values[i] as number, knownAt: fmtInstant(pts.knownAt[j] as number, tz()), vintageId: pts.vintageIds[j] ?? "" };
      });
      chart?.setData(chartPts, (v) => fmtValue(v, s.transform === "level" ? s.unit : "%"), (ms) => fmtPeriod(ms, s.frequency));
      renderRevisions(decodeVintages(vinBuf), s);
    } catch (err) {
      if (!disposed) log.warn("meco detail read failed", { kind: errorKind(err).kind });
    } finally {
      setBusy(-1);
    }
  }

  function renderRevisions(rows: VintageRow[], s: CatalogSeries): void {
    const sorted = [...rows].sort((a, b) => a.knownAt - b.knownAt || a.vintageId.localeCompare(b.vintageId));
    const withDelta: RevRow[] = sorted.map((r, i) => ({ ...r, delta: i === 0 ? null : r.value - (sorted[i - 1] as VintageRow).value })).reverse();
    const first = withDelta[0];
    revHead.textContent = first === undefined ? "Revisions" : `Revisions · ${fmtPeriod(first.date, s.frequency)}`;
    const now = asOfMs();
    const cols: Column<RevRow>[] = [
      {
        id: "known",
        header: "Known at",
        width: "minmax(96px, 1.1fr)",
        value: (r) => r.knownAt,
        render: (r) => {
          const rel = releasedText(r.knownAt, r.vintageId, tz(), now);
          const el = h("span", `macro__rel is-${rel.basis}`, rel.text);
          el.dataset["basis"] = rel.basis;
          tip(el, rel.tip);
          return el;
        },
      },
      { id: "value", header: "Value", align: "right", width: "minmax(56px, 0.8fr)", value: (r) => r.value, render: (r) => h("span", `macro__v${r.preliminary ? " is-prelim" : ""}`, fmtValue(r.value, s.unit)) },
      { id: "delta", header: "Δ", align: "right", width: "minmax(48px, 0.6fr)", value: (r) => r.delta, render: (r) => h("span", "macro__dim", fmtDelta(r.delta, s.unit)) },
      { id: "vintage", header: "Vintage", width: "minmax(80px, 1.4fr)", value: (r) => r.vintageId, render: (r) => h("span", "macro__vid", r.vintageId) },
    ];
    if (revGrid === null) {
      revGrid = DataTable<RevRow>({ columns: cols, rows: withDelta, rowKey: (r) => r.vintageId, size: "xs" });
      revHost.replaceChildren(revGrid.el);
    } else {
      revGrid.update({ columns: cols, rows: withDelta });
    }
    revHost.dataset["count"] = String(withDelta.length);
  }

  // ------------------------------------------------------------------ expectations

  function renderExpectations(): void {
    if (catalog === null) return renderEmpty();
    const known = focusCells.filter((c) => c.latest !== null);
    if (known.length === 0) {
      if (readErr !== null || syncing || syncFail !== null || isDemoFrozen()) return renderEmpty();
      setFooter([]);
      return showEmpty("no-focus", NO_FOCUS_LEAD, NO_FOCUS_REST);
    }
    setFooter([]);
    const meta = new Map(catalog.focusIndicators.map((f) => [f.token, f]));
    const rows: FocusRow[] = focusCells.map((c) => ({ ...c, label: meta.get(c.token)?.label ?? c.token, unit: meta.get(c.token)?.unit ?? "" }));
    if (focusSel === null || !known.some((c) => c.seriesId === focusSel)) focusSel = known[0]?.seriesId ?? null;
    const cols: Column<FocusRow>[] = [
      { id: "year", header: "Year", width: "minmax(48px, 0.6fr)", value: (r) => r.year, render: (r) => h("span", "macro__ind", String(r.year)) },
      { id: "median", header: "Median", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.latest, render: (r) => h("span", "macro__v", fmtValue(r.latest, r.unit)) },
      { id: "prev", header: "4 wk ago", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.fourWeeksAgo, render: (r) => h("span", "macro__dim", fmtValue(r.fourWeeksAgo, r.unit)) },
      {
        id: "delta",
        header: "Δ",
        align: "right",
        width: "minmax(56px, 0.7fr)",
        value: (r) => r.delta,
        render: (r) => h("span", "macro__delta", fmtDelta(r.delta, r.unit)),
        tone: (r) => (r.delta === null || r.delta === 0 ? "neutral" : r.delta > 0 ? "up" : "down"),
      },
      { id: "survey", header: "Survey", width: "minmax(80px, 1fr)", value: (r) => r.surveyDate, render: (r) => h("span", "macro__dim", r.surveyDate === null ? "—" : fmtPeriod(r.surveyDate, "daily")) },
    ];
    clearBody();
    focusGrid = DataTable<FocusRow>({
      columns: cols,
      rows,
      rowKey: (r) => r.seriesId,
      groupBy: (r) => `${r.label} · ${r.unit}`,
      size: "xs",
      ...(focusSel !== null ? { selectedKey: focusSel } : {}),
      onSelect: (key) => {
        focusSel = key;
        focusGrid?.update({ selectedKey: key });
        void track(readTrajectory());
      },
    });
    const top = h("div", "macro__top");
    top.append(focusGrid.el);
    const detail = h("div", "macro__detail macro__detail--single");
    const col = h("div", "macro__chart-col");
    chart = createMacroLineChart();
    col.append(detailHead, chart.el);
    detail.append(col);
    body.append(top, detail);
    root.dataset["state"] = "expectations";
    void track(readTrajectory());
  }

  async function readTrajectory(): Promise<void> {
    const id = focusSel;
    const cell = focusCells.find((c) => c.seriesId === id);
    if (disposed || id === null || cell === undefined || catalog === null) return;
    const ind = catalog.focusIndicators.find((f) => f.token === cell.token);
    detailHead.textContent = `${ind?.label ?? cell.token} ${cell.year} · median by survey date`;
    const my = seq;
    setBusy(1);
    try {
      const buf = await hub.queryArrowBatch(pitQuery(id, null, asOfUtc()));
      if (disposed || my !== seq || focusSel !== id) return;
      const pts = decodeSeries(buf);
      chart?.setData(
        pts.dates.map((d, i) => ({ date: d, value: pts.values[i] as number, knownAt: fmtInstant(pts.knownAt[i] as number, tz()), vintageId: pts.vintageIds[i] ?? "" })),
        (v) => fmtValue(v, ind?.unit ?? ""),
        (ms) => fmtPeriod(ms, "daily"),
      );
      root.dataset["trajectory"] = String(pts.dates.length);
    } catch (err) {
      if (!disposed) log.warn("meco trajectory read failed", { kind: errorKind(err).kind });
    } finally {
      setBusy(-1);
    }
  }

  // ------------------------------------------------------------------ state machine

  function renderEmpty(): void {
    setFooter([]);
    if (isDemoFrozen()) return showEmpty("demo", DEMO_LEAD, DEMO_REST);
    const blocked = syncFail !== null && ["NO_ROUTE", "MISSING_CREDENTIAL", "VAULT_LOCKED"].includes(syncFail.code);
    if (region === "US" && syncFail !== null && blocked) {
      const keys = ctx.openFunction === undefined ? undefined : [{ label: "Open KEYS", onClick: () => ctx.openFunction?.("KEYS") }];
      if (syncFail.code === "NO_ROUTE") return showEmpty("us-blocked", US_NOT_YET_LEAD, US_NOT_YET_REST, keys);
      return showEmpty("us-blocked", syncFail.lead, syncFail.rest, keys);
    }
    if (asOfDate !== null && firstCapture !== null) {
      return showEmpty("before-first", BEFORE_FIRST_LEAD, `(first captured ${fmtInstant(firstCapture, tz())}).`);
    }
    if (syncFail !== null) return showEmpty("sync-error", syncFail.lead, syncFail.rest);
    if (syncing) return showEmpty("syncing", SYNCING_LEAD, SYNCING_REST);
    if (readErr !== null && !isNotReady(readErr)) return showEmpty("offline", OFFLINE_LEAD, OFFLINE_REST);
    if (!loaded) return showEmpty("loading", LOADING_LEAD, "");
    return showEmpty("not-synced", NOT_SYNCED_LEAD, NOT_SYNCED_REST);
  }

  function render(): void {
    if (disposed) return;
    root.dataset["region"] = region;
    root.dataset["tab"] = tab;
    const hasData = tab === "monitor" ? lines.some((l) => l.latest !== null) : focusCells.some((c) => c.latest !== null);
    setNote(syncFail !== null && hasData ? syncFail.lead : null, syncFail?.rest ?? "");
    if (tab === "expectations") renderExpectations();
    else {
      if (root.dataset["state"] !== "monitor") clearBody();
      renderMonitor();
    }
  }

  /** Re-reads the active tab at the current as-of. */
  async function read(): Promise<void> {
    const my = ++seq;
    const asOf = asOfUtc();
    setBusy(1);
    try {
      if (catalog === null) catalog = await loadCatalog(hub);
      if (disposed || my !== seq) return;
      if (tab === "monitor") {
        const rows = decodeMonitor(await hub.queryArrowBatch(monitorQuery(region, false, asOf)));
        if (disposed || my !== seq) return;
        lines = monitorLines(
          catalog.series.filter((s) => s.region === region),
          rows,
        );
        readErr = null;
        if (rows.length > 0) reportFreshness(Math.max(...rows.map((r) => r.knownAt)));
        if (rows.length === 0 && asOfDate !== null) firstCapture = await firstCaptureNow();
      } else {
        const asOfN = Date.parse(asOf);
        const years = focusYears(asOfN, catalog.focusReferenceYears);
        // Seventy days of surveys cover the four-weeks-earlier median.
        const start = isoDate(asOfN - 70 * 86_400_000);
        const cat = catalog;
        const cells = await Promise.all(
          cat.focusIndicators.flatMap((f) => years.map(async (y) => focusCell(f.token, y, decodeSeries(await hub.queryArrowBatch(pitQuery(focusSeriesId(f.token, y), start, asOf)))))),
        );
        if (disposed || my !== seq) return;
        focusCells = cells;
        readErr = null;
      }
    } catch (err) {
      if (disposed || my !== seq) return;
      readErr = err;
      lines =
        catalog === null
          ? []
          : monitorLines(
              catalog.series.filter((s) => s.region === region),
              [],
            );
      focusCells = [];
      if (!isNotReady(err)) log.warn("meco read failed", { kind: errorKind(err).kind });
    } finally {
      setBusy(-1);
    }
    if (disposed || my !== seq) return;
    loaded = true;
    render();
  }

  /** The earliest first print Sentinel holds now: the "first captured …" of an empty past as-of. */
  async function firstCaptureNow(): Promise<number | null> {
    try {
      const rows = decodeMonitor(await hub.queryArrowBatch(monitorQuery(region, false, new Date().toISOString())));
      return rows.length === 0 ? null : Math.min(...rows.map((r) => r.firstKnownAt));
    } catch {
      return null;
    }
  }

  /** Reads stored data, asks the host to sync the region (`force` from Refresh), then re-reads. */
  async function refresh(force: boolean): Promise<void> {
    segRegion.update({ activeId: region });
    await read();
    if (disposed || isDemoFrozen()) return;
    syncing = true;
    if (!lines.some((l) => l.latest !== null)) render();
    const mine = region;
    setBusy(1);
    let res: HostSyncResult;
    try {
      res = await syncMacro(hub, "macro_series", mine, force, () => !disposed && region === mine);
    } finally {
      setBusy(-1);
    }
    if (disposed || region !== mine) return;
    syncing = false;
    if (res.kind === "reload") {
      syncFail = null;
      await read();
      return;
    }
    if (res.kind === "error") {
      log.info("meco host sync unavailable", { code: res.code });
      syncFail = res;
    }
    render();
  }

  const ready = track(refresh(false)).catch(() => undefined);

  return {
    ready,
    async idle() {
      while (pending.size > 0) await Promise.allSettled([...pending]);
    },
    setVisible() {
      /* no timers: reads happen on user action only */
    },
    unmount() {
      if (disposed) return;
      disposed = true;
      clearBody();
      noteSt?.destroy();
      for (const p of parts) p.destroy();
      root.remove();
      if (host !== undefined) {
        host.setHelp(undefined);
        host.setBusy(false);
      }
    },
  };
}
