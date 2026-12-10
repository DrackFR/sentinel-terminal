// G / GIP / GIP5 chart widget (SPEC-0008 §4.4). Lightweight Charts over Arrow OHLCV history; the
// drawing layer (drawings/layer.ts, frozen contract drawings/layer-types.ts) owns the left toolbar
// and the drawings. Mode from ctx.invokedCode: G (history, up to 100,000 bars), GIP (1 session of
// 1-minute bars), GIP5 (5 sessions), the latter two with a forming bar built from live quotes.
import { missingSecurityText } from "../data/identity-status";
import { tableFromIPC } from "apache-arrow";
import {
  AreaSeries,
  BarSeries,
  BaselineSeries,
  CandlestickSeries,
  ColorType,
  CrosshairMode,
  LineSeries,
  LineStyle,
  TickMarkType,
  createChart,
} from "lightweight-charts";
import type { IChartApi, IPriceLine, ISeriesApi, MouseEventParams, SeriesType, Time } from "lightweight-charts";
import type { OhlcvArrowQuery, UserStateStore, WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { Checkbox, DemoBadge, EmptyState, Select, Statement, getPanelHost } from "../../../ui";
import type { ExportFormat, ExportResult, PanelHost } from "../../../ui";
import { decodeQuoteRows } from "../data/arrow";
import type { QuoteRow } from "../data/arrow";
import type { DemoHub } from "../data/demo-hub";
import { demoOhlcv, isDemoFrozen, isDemoStateMode, isIntervalRejection, withDemoFallback } from "../data/demo-hub";
import { parseListing, syncDailyBars } from "../data/host-sync";
import { DATASET_PROFILE, decodeProfile, isNotReady, queryDataset } from "../data/datasets";
import { demoSecurityByFigi } from "../data/demo-securities";
import type { FreshnessMeta } from "../data/types";
import { DEMO_INSTANT_MS, PERSONAL_USE_LABEL, PERSONAL_USE_NOTE, PERSONAL_USE_SOURCE, demoMeta } from "../data/types";
import { resolveUserState } from "../data/user-state";
import { micTimeZone } from "../qm/lists/time";
import { decodeOhlcvArrow, isPersonalUseArrow } from "./arrow_ohlcv_adapter";
import { barsToCsv } from "./core/csv";
import { formatBarDate, legendFor } from "./core/legend";
import { resampleBars } from "./core/resample";
import type { ChartType } from "./core/series";
import { CHART_TYPES as SERIES_TYPES, closeOnly, effectiveChartType, isCandleType, lastPricedIndex, toSeriesData } from "./core/series";
import type { Bars, ChartInterval, PriceAdjustmentMode, ScopeClass } from "./core/types";
import { INTERVALS, allocBars, scopeOf, toOhlcvInterval } from "./core/types";
import { createDrawingLayer } from "./drawings/layer";
import type { DrawingLayer, DrawingLayerHost } from "./drawings/layer-types";
import { DRAWING_TOOLS } from "./drawings/tools";
import type { ActiveIndicator, IndicatorsView } from "./indicators-view";
import { createIndicatorsView } from "./indicators-view";
import type { IndicatorId, IndicatorParams } from "./indicators/registry";
import { defaultParams, getIndicator } from "./indicators/registry";
import { sessionKeys } from "./indicators/vwap";
import { createLegendView } from "./legend-view";
import type { LinkPeriod, LinkWiring } from "./link-wiring";
import { wireLink } from "./link-wiring";
import { mountKey } from "./link/logic";
import type { ChartTemplateV1, TemplateValidation } from "./templates";
import { CHART_TYPES as TEMPLATE_CHART_TYPES } from "./templates";
import type { ChartPalette } from "./theme";
import { THEME_UNAVAILABLE_TEXT, readChartFont, readChartPalette, toChartColor, watchTheme } from "./theme";
import { openIndicatorSettings, openIndicatorsMenu } from "./toolbar/indicators-menu";
import { createTemplateStore, openLoadMenu, openManagePopover, openSaveAsPopover } from "./toolbar/templates-menu";
import type { ChartRange, TopBar } from "./toolbar/top-bar";
import { ADJUSTMENT_LABELS, createTopBar, intervalTitle } from "./toolbar/top-bar";
import "./chart.css";

const log = getLogger("widgets.core");

export type ChartMode = "G" | "GIP" | "GIP5";

/** §4.4: G loads up to 100,000 bars. */
export const MAX_BARS = 100_000;
/** No quote for this long → freshness S and a dimmed last-price tag (§4.4 States). */
export const QUOTE_SILENCE_MS = 15_000;
/** Snapshot confirmation statement lifetime (§4.4). */
export const SNAPSHOT_CONFIRM_MS = 2_000;
/** Pending quote rows above which they are folded into the bars before the next frame. */
export const PENDING_FOLD_ROWS = 2_000;

export const LINK_NS = "chart.link";
export const SETTINGS_NS = "chart.settings";
export const LINK_OFF_JSON = '{"on":false}';
export const LINK_TOGGLE_LABEL = "Sync crosshair and range with link group";

export const NO_SECURITY_LEAD = "No security selected.";
export const NO_SECURITY_REST = "Type a ticker in the panel's security selector.";
export const NO_BARS_LEAD = "No bars in this range.";
export const NO_BARS_REST = "Try a longer range or another interval.";
export const ADJUSTMENT_UNAVAILABLE_LEAD = "Adjustment unavailable.";
export const ADJUSTMENT_UNAVAILABLE_REST = "Showing Raw prices.";
export const HISTORY_UNAVAILABLE_LEAD = "History unavailable.";
export const HISTORY_UNAVAILABLE_REST = "The data service returned no bars for this request.";
export const SNAPSHOT_COPIED_LEAD = "Snapshot copied.";
export const SNAPSHOT_COPIED_REST = "The chart PNG is on the clipboard.";
export const SNAPSHOT_NO_CLIPBOARD_LEAD = "Snapshot ready.";
export const SNAPSHOT_NO_CLIPBOARD_REST = "The clipboard is unavailable; use Options → Export PNG.";
export const SNAPSHOT_FAILED_LEAD = "Snapshot failed.";
export const SNAPSHOT_FAILED_REST = "The chart could not be captured.";
/** Rejection message of Options → Export PNG when the capture fails (never a 0-byte PNG). */
export const PNG_CAPTURE_FAILED = "chart capture failed";
/** Root class while the Panel Host shows its DEMO DATA label: the chart body leaves a free strip
 *  at the bottom for the label, so it never covers the time axis. */
export const DEMO_STRIP_CLASS = "has-demo-strip";

/** GIP/GIP5 intervals the host serves (SPEC-0011 C2 Amendment). */
export const GIP_INTERVALS: readonly ChartInterval[] = ["1m", "5m", "15m"];
/** Re-ask delay and bound after a `NOT_KNOWN_AS_OF` intraday answer (first fetch still landing). */
export const INTRADAY_RETRY_MS = 1_500;
export const INTRADAY_RETRY_MAX = 5;
export const INTRADAY_OFF_LEAD = "Intraday bars come from a personal-use source.";
export const INTRADAY_OFF_REST = "Turn on personal-use sources in Settings to draw them.";
export const INTRADAY_IDENTITY_LEAD = "This listing could not be verified.";
export const INTRADAY_IDENTITY_REST = "Intraday bars are drawn only for a verified ticker and exchange.";
export const INTRADAY_UPSTREAM_LEAD = "Intraday bars are unavailable right now.";
export const INTRADAY_UPSTREAM_REST = "The source did not answer; reload in a minute.";

function intervalSeconds(i: ChartInterval): number {
  return i === "5m" ? 300 : i === "15m" ? 900 : 60;
}

/** The `reason` of the host's `sentinel.status` on an intraday answer (null when absent or unreadable). */
export function intradayStatusReason(buf: ArrayBuffer): string | null {
  try {
    if (buf.byteLength === 0) return null;
    const raw = tableFromIPC(new Uint8Array(buf)).schema.metadata.get("sentinel.status");
    if (raw === undefined) return null;
    const j: unknown = JSON.parse(raw);
    const r = typeof j === "object" && j !== null ? (j as { reason?: unknown }).reason : null;
    return typeof r === "string" ? r : null;
  } catch {
    return null;
  }
}

/** The statement for an empty intraday answer, by the host's reason (null = the generic one). */
export function intradayEmpty(reason: string | null): { lead: string; rest: string } | null {
  if (reason === "NO_SOURCE" || reason === "OPT_IN_REQUIRED") return { lead: INTRADAY_OFF_LEAD, rest: INTRADAY_OFF_REST };
  if (reason === "IDENTITY_UNVERIFIED" || reason === "IDENTITY_UNAVAILABLE" || reason === "IDENTITY_MISMATCH")
    return { lead: INTRADAY_IDENTITY_LEAD, rest: INTRADAY_IDENTITY_REST };
  if (reason === "UPSTREAM" || reason === "RATE_LIMITED" || reason === "NO_ROUTE") return { lead: INTRADAY_UPSTREAM_LEAD, rest: INTRADAY_UPSTREAM_REST };
  return null;
}

export function chartModeOf(ctx: Pick<WidgetMountContext, "invokedCode" | "commandCode">): ChartMode {
  const code = (ctx.invokedCode || ctx.commandCode || "G").toUpperCase();
  return code === "GIP5" ? "GIP5" : code === "GIP" ? "GIP" : "G";
}

// ------------------------------------------------------------------------------------------------
// Colours (every value comes from chart/theme.ts; no literal anywhere)
// ------------------------------------------------------------------------------------------------

function hex2(v: number): string {
  return Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, "0");
}

const HEX6 = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/;
const RGBA_OUT = /^rgba\((\d{1,3}), (\d{1,3}), (\d{1,3}), ([\d.]+)\)$/;

/** A normalised palette colour with its alpha multiplied by `mul` (null in, null out). */
export function alphaColor(color: string | null, mul: number): string | null {
  if (color === null) return null;
  let r: number;
  let g: number;
  let b: number;
  let a: number;
  const h = HEX6.exec(color);
  if (h !== null) {
    r = parseInt(h[1] ?? "0", 16);
    g = parseInt(h[2] ?? "0", 16);
    b = parseInt(h[3] ?? "0", 16);
    a = 1;
  } else {
    const m = RGBA_OUT.exec(color);
    if (m === null) return null;
    r = Number(m[1]);
    g = Number(m[2]);
    b = Number(m[3]);
    a = Number(m[4]);
  }
  const out = Math.max(0, Math.min(1, a * mul));
  return toChartColor(["#", hex2(r), hex2(g), hex2(b), hex2(out * 255)].join(""));
}

function opt(key: string, value: string | null): Record<string, string> {
  return value === null ? {} : { [key]: value };
}

// ------------------------------------------------------------------------------------------------
// Series construction
// ------------------------------------------------------------------------------------------------

type AnySeries = ISeriesApi<SeriesType>;

function seriesDefinition(type: ChartType): typeof CandlestickSeries | typeof BarSeries | typeof LineSeries | typeof AreaSeries | typeof BaselineSeries {
  switch (type) {
    case "bars":
      return BarSeries;
    case "line":
      return LineSeries;
    case "area":
      return AreaSeries;
    case "baseline":
      return BaselineSeries;
    default:
      return CandlestickSeries;
  }
}

/** Main-series options. The last value is shown by the dedicated last-price line (see lastLineOptions). */
export function mainSeriesOptions(type: ChartType, pal: ChartPalette, baseValue: number): Record<string, unknown> {
  const common = { lastValueVisible: false, priceLineVisible: false };
  const up = pal.up;
  const down = pal.down;
  switch (type) {
    case "candles":
    case "heikin-ashi":
    case "hollow":
      return {
        ...common,
        ...opt("upColor", type === "hollow" ? pal.bg : up),
        ...opt("downColor", down),
        ...opt("borderUpColor", up),
        ...opt("borderDownColor", down),
        ...opt("wickUpColor", up),
        ...opt("wickDownColor", down),
        borderVisible: true,
      };
    case "bars":
      return { ...common, ...opt("upColor", up), ...opt("downColor", down), thinBars: true };
    case "line":
      return { ...common, ...opt("color", pal.accent), lineWidth: 2 };
    case "area":
      return {
        ...common,
        ...opt("lineColor", pal.accent),
        ...opt("topColor", alphaColor(pal.accent, 0.28)),
        ...opt("bottomColor", alphaColor(pal.accent, 0)),
        lineWidth: 2,
      };
    case "baseline":
      return {
        ...common,
        baseValue: { type: "price", price: Number.isFinite(baseValue) ? baseValue : 0 },
        ...opt("topLineColor", up),
        ...opt("topFillColor1", pal["up-fill"]),
        ...opt("topFillColor2", alphaColor(pal["up-fill"], 0.25)),
        ...opt("bottomLineColor", down),
        ...opt("bottomFillColor1", alphaColor(pal["down-fill"], 0.25)),
        ...opt("bottomFillColor2", pal["down-fill"]),
        lineWidth: 2,
      };
  }
}

/** Last-price tag (§4.4): dotted price line + axis label, fill --up/--down by the last bar's
 *  direction, --bg text; dimmed on quote silence. */
export function lastLineOptions(bars: Bars, pal: ChartPalette, dim: boolean): Record<string, unknown> {
  const i = lastPricedIndex(bars);
  const price = i < 0 ? Number.NaN : (bars.close[i] ?? Number.NaN);
  // UI v2: a neutral tag (text-coloured plate, ground-coloured figure) on a dashed line; the move's direction
  // is told by the candles and the title bar, not by the tag.
  const base = pal.text;
  const fill = dim ? alphaColor(base, 0.45) : base;
  return {
    price: Number.isFinite(price) ? price : 0,
    lineVisible: Number.isFinite(price),
    axisLabelVisible: Number.isFinite(price),
    lineWidth: 1,
    lineStyle: LineStyle.Dashed,
    title: "",
    ...opt("color", fill),
    ...opt("axisLabelColor", fill),
    ...opt("axisLabelTextColor", pal.bg),
  };
}

const dtfCache = new Map<string, Intl.DateTimeFormat>();
function dtf(zone: string, kind: "hm" | "day" | "month" | "year"): Intl.DateTimeFormat {
  const key = `${zone}|${kind}`;
  let f = dtfCache.get(key);
  if (f === undefined) {
    const o: Intl.DateTimeFormatOptions =
      kind === "hm"
        ? { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }
        : kind === "day"
          ? { day: "2-digit" }
          : kind === "month"
            ? { month: "short" }
            : { year: "numeric" };
    try {
      f = new Intl.DateTimeFormat("en-US", { ...o, timeZone: zone });
    } catch {
      f = new Intl.DateTimeFormat("en-US", { ...o, timeZone: "UTC" });
    }
    dtfCache.set(key, f);
  }
  return f;
}

/** Axis tick labels: intraday in the exchange zone, D/W/M in UTC (bar times are UTC dates). */
export function tickLabel(time: number, type: number, zone: string): string {
  const d = new Date(time * 1000);
  switch (type) {
    case TickMarkType.Year:
      return dtf(zone, "year").format(d);
    case TickMarkType.Month:
      return dtf(zone, "month").format(d);
    case TickMarkType.DayOfMonth:
      return dtf(zone, "day").format(d);
    default:
      return dtf(zone, "hm").format(d);
  }
}

function sliceBars(b: Bars, from: number, to: number): Bars {
  const lo = Math.max(0, from);
  const hi = Math.min(b.length, to);
  return {
    length: Math.max(0, hi - lo),
    time: b.time.subarray(lo, hi),
    open: b.open.subarray(lo, hi),
    high: b.high.subarray(lo, hi),
    low: b.low.subarray(lo, hi),
    close: b.close.subarray(lo, hi),
    volume: b.volume.subarray(lo, hi),
    ...(b.lastTime !== undefined ? { lastTime: b.lastTime.subarray(lo, hi) } : {}),
  };
}

/** The last `max` bars. */
export function capBars(b: Bars, max: number): Bars {
  return b.length <= max ? b : sliceBars(b, b.length - max, b.length);
}

/** Decodes an Arrow OHLCV buffer, converts it for the chart type and calls setData (§5 budget). */
export function decodeAndSetData(buffer: ArrayBuffer, series: AnySeries, type: ChartType): Bars {
  const bars = capBars(decodeOhlcvArrow(buffer), MAX_BARS);
  series.setData(toSeriesData(bars, effectiveChartType(type, bars)) as never);
  return bars;
}

/** The history bars before the first live bar, then the live bars (whose forming bar may have been
 *  updated by quotes). Used to re-slice GIP/GIP5 sessions in another zone without a refetch. */
export function mergeLive(history: Bars, live: Bars): Bars {
  if (live.length === 0) return history;
  const first = live.time[0] ?? Number.NaN;
  let k = 0;
  while (k < history.length && (history.time[k] ?? Number.NaN) < first) k++;
  if (k === 0) return live;
  const out = allocBars(k + live.length);
  const cols = ["time", "open", "high", "low", "close", "volume"] as const;
  for (const c of cols) {
    out[c].set(history[c].subarray(0, k), 0);
    out[c].set(live[c].subarray(0, live.length), k);
  }
  return out;
}

/** The bars of the last `sessions` exchange-local sessions. */
export function lastSessions(b: Bars, sessions: number, zone: string): Bars {
  if (b.length === 0) return b;
  let keys: Float64Array;
  try {
    keys = sessionKeys(b.time, zone);
  } catch {
    keys = sessionKeys(b.time, "UTC");
  }
  let seen = 0;
  let prev = Number.NaN;
  let start = 0;
  for (let i = b.length - 1; i >= 0; i--) {
    const k = keys[i] ?? Number.NaN;
    if (k !== prev) {
      seen++;
      prev = k;
      if (seen > sessions) {
        start = i + 1;
        break;
      }
    }
  }
  return sliceBars(b, start, b.length);
}

/** Growable bar columns for the GIP forming bar. */
class BarBuffer {
  private cap: number;
  n: number;
  time: Float64Array;
  open: Float64Array;
  high: Float64Array;
  low: Float64Array;
  close: Float64Array;
  volume: Float64Array;
  constructor(src: Bars) {
    this.n = src.length;
    this.cap = Math.max(16, src.length + 64);
    this.time = this.alloc(src.time);
    this.open = this.alloc(src.open);
    this.high = this.alloc(src.high);
    this.low = this.alloc(src.low);
    this.close = this.alloc(src.close);
    this.volume = this.alloc(src.volume);
  }
  private alloc(s: Float64Array): Float64Array {
    const a = new Float64Array(this.cap).fill(Number.NaN);
    a.set(s.subarray(0, Math.min(s.length, this.cap)));
    return a;
  }
  push(t: number, o: number, h: number, l: number, c: number, v: number): void {
    if (this.n >= this.cap) {
      this.cap *= 2;
      this.time = this.alloc(this.time);
      this.open = this.alloc(this.open);
      this.high = this.alloc(this.high);
      this.low = this.alloc(this.low);
      this.close = this.alloc(this.close);
      this.volume = this.alloc(this.volume);
    }
    const i = this.n++;
    this.time[i] = t;
    this.open[i] = o;
    this.high[i] = h;
    this.low[i] = l;
    this.close[i] = c;
    this.volume[i] = v;
  }
  view(): Bars {
    const n = this.n;
    return {
      length: n,
      time: this.time.subarray(0, n),
      open: this.open.subarray(0, n),
      high: this.high.subarray(0, n),
      low: this.low.subarray(0, n),
      close: this.close.subarray(0, n),
      volume: this.volume.subarray(0, n),
    };
  }
}

const FRESH_RANK: Readonly<Record<FreshnessMeta["code"], number>> = { A: 0, L: 1, "*": 2, S: 3, STALE: 4 };

/** Panel freshness = the worst of its live inputs (D5). */
export function worstFreshness(metas: readonly FreshnessMeta[]): FreshnessMeta | null {
  let w: FreshnessMeta | null = null;
  for (const m of metas) if (w === null || FRESH_RANK[m.code] > FRESH_RANK[w.code]) w = m;
  return w;
}

function errKind(err: unknown): string {
  if (typeof err === "object" && err !== null && typeof (err as { kind?: unknown }).kind === "string") return (err as { kind: string }).kind;
  return err instanceof RangeError ? "range" : "other";
}

function defaultRange(mode: ChartMode, interval: ChartInterval): ChartRange {
  if (mode === "GIP") return "1D";
  if (mode === "GIP5") return "5D";
  if (interval === "W") return "5Y";
  if (interval === "M") return "MAX";
  if (scopeOf(interval) === "I") return "5D";
  return "1Y";
}

function chartTypeFromTemplate(label: string): ChartType {
  return SERIES_TYPES.find((c) => c.label === label)?.id ?? "candles";
}

function chartTypeToTemplate(type: ChartType): ChartTemplateV1["chartType"] {
  const label = SERIES_TYPES.find((c) => c.id === type)?.label ?? "Candles";
  return (TEMPLATE_CHART_TYPES as readonly string[]).includes(label) ? (label as ChartTemplateV1["chartType"]) : "Candles";
}

type MagnetDefault = "off" | "weak" | "strong";
interface ChartSettings {
  interval?: ChartInterval;
  chartType?: ChartType;
  magnet?: MagnetDefault;
}

function parseSettings(raw: string | undefined): ChartSettings {
  if (raw === undefined) return {};
  try {
    const v: unknown = JSON.parse(raw);
    if (typeof v !== "object" || v === null) return {};
    const o = v as Record<string, unknown>;
    const out: ChartSettings = {};
    const iv = o["interval"];
    if (typeof iv === "string" && (INTERVALS as readonly string[]).includes(iv)) out.interval = iv as ChartInterval;
    const ct = o["chartType"];
    if (typeof ct === "string" && SERIES_TYPES.some((c) => c.id === ct)) out.chartType = ct as ChartType;
    const mg = o["magnet"];
    if (mg === "off" || mg === "weak" || mg === "strong") out.magnet = mg;
    return out;
  } catch {
    return {};
  }
}

// ------------------------------------------------------------------------------------------------
// Widget
// ------------------------------------------------------------------------------------------------

export interface ChartHandle {
  unmount(): void;
  setVisible(visible: boolean): void;
}

interface StatementEntry {
  readonly el: HTMLElement;
  destroy(): void;
  timer?: ReturnType<typeof setTimeout>;
}

export function mountChart(container: HTMLElement, ctx: WidgetMountContext): ChartHandle {
  const mode = chartModeOf(ctx);
  const figi = ctx.canonicalFigi;
  const symbol = ctx.symbolDisplay ?? "";
  const panelHost: PanelHost | undefined = getPanelHost(container);

  const root = document.createElement("div");
  root.className = "chart-widget";
  root.tabIndex = 0;
  root.dataset["mode"] = mode;
  root.setAttribute("role", "region");
  root.setAttribute("aria-label", "Chart");
  container.append(root);

  if (figi === undefined || figi === "") {
    return mountEmpty(root, ctx);
  }

  let disposed = false;
  let visible = true;
  const frozen = isDemoFrozen();
  const hub: DemoHub = withDemoFallback(ctx.dataHub, {
    frozen,
    symbolOf: (f) => (f === figi && symbol !== "" ? symbol : undefined),
  });
  // Exchange time zone (D1): from the C1 ref.profile MIC of the real hub; the demo directory is used
  // only in demo mode and only by FIGI. UTC until one of them is known.
  const demoZone = (): string => micTimeZone(demoSecurityByFigi(figi)?.exchangeMic) ?? "UTC";
  let zone = frozen ? demoZone() : "UTC";
  let zoneFromProfile = false;
  let zoneDirty = false;
  const warned = new Set<string>();

  // ---- state ---------------------------------------------------------------------------------
  let c2: "unknown" | "no" = "unknown";
  // SPEC-0011 C2 Amendment: GIP/GIP5 draw host-served 1m/5m/15m bars (personal use, display-only).
  let intervals: ChartInterval[] = mode === "G" ? [...INTERVALS] : [...GIP_INTERVALS];
  let interval: ChartInterval = mode === "G" ? "D" : "1m";
  let requestedType: ChartType = "candles";
  // Intraday bars are as traded: GIP opens on raw prices.
  let adjustment: PriceAdjustmentMode = mode === "G" ? "SplitAdjusted" : "Raw";
  let range: ChartRange = defaultRange(mode, interval);
  let active: ActiveIndicator[] = [{ uid: "ind-1", id: "Volume", params: {} }];
  let uidSeq = 1;
  let templateName: string | null = null;
  let linkOn = true;
  let explicitDemo = false;
  /** GIP: the host's reason for an empty intraday answer (`sentinel.status`), or null. */
  let intradayReason: string | null = null;
  let notKnownRetries = 0;
  /** The drawn history came (in part) from a personal-use source: labelled in the title (D5). */
  let personalUse = false;
  let demoShown = false;
  let bars: Bars = allocBars(0);
  /** GIP/GIP5: the fetched history before session slicing (re-sliced when the zone changes). */
  let history: Bars | null = null;
  let loaded = false;
  let buffer: BarBuffer | null = null;
  /** Lowest buffer index changed by folded quotes since the last paint, and whether the buffer was
   *  empty before the first of those folds. */
  let foldedFrom = Number.POSITIVE_INFINITY;
  let foldedIntoEmpty = false;
  let seriesType: ChartType = "candles";
  let loadSeq = 0;
  let hovering = -1;
  let historyMeta: FreshnessMeta | null = null;
  let quoteMeta: FreshnessMeta | null = null;
  let silent = false;
  let silenceTimer: ReturnType<typeof setTimeout> | undefined;
  let quoteUnsub: (() => Promise<void>) | null = null;
  let quoteSubscribed = false;
  let pendingRows: QuoteRow[] = [];
  let prevCumVolume = Number.NaN;
  let rafId: number | null = null;
  let dirty = false;
  let paletteRead = readChartPalette({ warned });
  let palette: ChartPalette = paletteRead.palette;
  let settingsCache: ChartSettings = {};
  const popovers = new Set<{ close(): void }>();
  const timers = new Set<ReturnType<typeof setTimeout>>();

  // Demo mode for user state (§4.6): the frozen demo workspace or a mock hub; a real hub that only
  // rejects (fallback (b)) keeps C4 or the localStorage fallback, so user state persists.
  const store = (): UserStateStore => resolveUserState(ctx, isDemoStateMode(hub, frozen));
  const templates = createTemplateStore(store);

  // ---- DOM -----------------------------------------------------------------------------------
  const body = document.createElement("div");
  body.className = "chart-body";
  const toolsEl = document.createElement("div");
  toolsEl.className = "chart-tools";
  const main = document.createElement("div");
  main.className = "chart-main";
  const plotEl = document.createElement("div");
  plotEl.className = "chart-plot";
  const legend = createLegendView();
  const overlay = document.createElement("div");
  overlay.className = "chart-statements";
  overlay.setAttribute("role", "status");
  main.append(plotEl, legend.el, overlay);
  body.append(toolsEl, main);

  const topBar: TopBar = createTopBar(
    { interval, intervals, chartType: requestedType, closeOnly: false, range, adjustment, canUndo: false, canRedo: false, templateName },
    {
      onInterval: (i) => {
        if (i === interval) return;
        interval = i;
        void load("interval");
      },
      onChartType: (t) => {
        if (!disposed) setChartType(t);
      },
      onIndicators: (anchor) => openIndicators(anchor),
      onUndo: () => {
        layer?.undo();
        syncHistory();
      },
      onRedo: () => {
        layer?.redo();
        syncHistory();
      },
      onRange: (r) => {
        range = r;
        applyRangeSelection();
        link.afterLoad(mountKey(range, interval));
      },
      onAdjustment: (m) => {
        if (m === adjustment) return;
        adjustment = m;
        void load("adjustment");
      },
      onSaveTemplate: (anchor) => {
        if (disposed) return;
        if (templateName === null) openSaveAs(anchor);
        else void saveTemplate(templateName);
      },
      onSaveTemplateAs: (anchor) => openSaveAs(anchor),
      onLoadTemplate: (anchor) => void openLoad(anchor),
      onManageTemplates: (anchor) => void openManage(anchor),
      onFullscreen: () => fullscreen(),
      onSnapshot: () => void snapshot(),
    },
  );
  root.append(topBar.el, body);

  let demoBadge: { el: HTMLElement; destroy(): void } | null = null;
  const showDemo = (): void => {
    if (demoShown || disposed) return;
    demoShown = true;
    if (panelHost !== undefined) {
      // The host's label sits at the bottom right of the panel body: keep it off the time axis.
      root.classList.add(DEMO_STRIP_CLASS);
      panelHost.setDemoData(true);
    } else {
      demoBadge = DemoBadge();
      demoBadge.el.classList.add("chart-demo-badge");
      main.append(demoBadge.el);
    }
  };
  /** Removes the label once the data shown is no longer demo (a cold-start fallback re-read from storage). */
  const hideDemo = (): void => {
    if (!demoShown || disposed) return;
    demoShown = false;
    if (panelHost !== undefined) {
      root.classList.remove(DEMO_STRIP_CLASS);
      panelHost.setDemoData(false);
    } else {
      demoBadge?.destroy();
      demoBadge = null;
    }
  };
  const offDemo = hub.onDemoChange((served) => {
    if (served) showDemo();
  });

  // ---- statements ----------------------------------------------------------------------------
  const statements = new Map<string, StatementEntry>();
  const setStatement = (key: string, lead: string | null, rest?: string, ttlMs?: number): void => {
    const prev = statements.get(key);
    if (prev !== undefined) {
      if (prev.timer !== undefined) {
        clearTimeout(prev.timer);
        timers.delete(prev.timer);
      }
      prev.destroy();
      statements.delete(key);
    }
    if (lead === null || disposed) return;
    const st = Statement({ lead, ...(rest !== undefined ? { rest } : {}), size: "sm" });
    st.el.dataset["key"] = key;
    const entry: StatementEntry = { el: st.el, destroy: () => st.destroy() };
    if (ttlMs !== undefined) {
      const t = setTimeout(() => {
        timers.delete(t);
        setStatement(key, null);
      }, ttlMs);
      timers.add(t);
      entry.timer = t;
    }
    statements.set(key, entry);
    overlay.append(st.el);
  };

  // ---- chart ---------------------------------------------------------------------------------
  const isIntraday = (): boolean => scopeOf(interval) === "I";
  const font = readChartFont();
  /** Axis tick labels and crosshair time labels in the current exchange zone. */
  const timeOptions = (): { timeScale: Record<string, unknown>; localization: Record<string, unknown> } => ({
    timeScale: {
      tickMarkFormatter: (time: Time, type: number) => (typeof time === "number" ? tickLabel(time, type, isIntraday() ? zone : "UTC") : ""),
    },
    localization: {
      locale: "en-US",
      timeFormatter: (time: Time) => (typeof time === "number" ? formatBarDate(time, interval, zone) : ""),
    },
  });
  const chartOptions = (): Record<string, unknown> => {
    const p = palette;
    const grid = alphaColor(p.line, 0.6);
    const time = timeOptions();
    return {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, ...opt("color", p.bg) },
        ...opt("textColor", p["text-muted"]),
        ...(font.fontFamily !== null ? { fontFamily: font.fontFamily } : {}),
        ...(font.fontSize !== null ? { fontSize: font.fontSize } : {}),
        attributionLogo: false,
        panes: { ...opt("separatorColor", p.line), ...opt("separatorHoverColor", alphaColor(p.accent, 0.3)) },
      },
      grid: { vertLines: { ...opt("color", grid) }, horzLines: { ...opt("color", grid) } },
      crosshair: {
        mode: CrosshairMode.Normal,
        vertLine: { ...opt("color", p["text-muted"]), style: LineStyle.Dashed, width: 1, ...opt("labelBackgroundColor", p.surface) },
        horzLine: { ...opt("color", p["text-muted"]), style: LineStyle.Dashed, width: 1, ...opt("labelBackgroundColor", p.surface) },
      },
      rightPriceScale: { ...opt("borderColor", p.line), scaleMargins: { top: 0.08, bottom: 0.08 } },
      timeScale: {
        lockVisibleTimeRangeOnResize: true,
        ...opt("borderColor", p.line),
        timeVisible: isIntraday(),
        secondsVisible: false,
        rightOffset: 4,
        ...time.timeScale,
      },
      localization: time.localization,
    };
  };
  const chart: IChartApi = createChart(plotEl, chartOptions() as never);
  let series: AnySeries = chart.addSeries(seriesDefinition(seriesType), mainSeriesOptions(seriesType, palette, Number.NaN) as never, 0) as AnySeries;
  let lastLine: IPriceLine | null = null;
  const indicators: IndicatorsView = createIndicatorsView(chart);

  const firstClose = (): number => {
    for (let i = 0; i < bars.length; i++) {
      const c = bars.close[i] ?? Number.NaN;
      if (Number.isFinite(c)) return c;
    }
    return Number.NaN;
  };

  /** Replaces the main series (chart type). The drawing layer is rebound to the new series, keeping
   *  its drawings, undo/redo stacks, magnet, hide-all and active tool (§4.4, §4.4.2). */
  const rebuildSeries = (type: ChartType): void => {
    const old = series;
    if (lastLine !== null) {
      old.removePriceLine(lastLine);
      lastLine = null;
    }
    seriesType = type;
    series = chart.addSeries(seriesDefinition(type), mainSeriesOptions(type, palette, firstClose()) as never, 0) as AnySeries;
    layer?.rebindSeries(series);
    chart.removeSeries(old);
  };

  const updateLastLine = (): void => {
    const o = lastLineOptions(bars, palette, silent);
    if (lastLine === null) lastLine = series.createPriceLine(o as never);
    else lastLine.applyOptions(o as never);
  };

  const indCtx = (): { interval: ChartInterval; timeZone: string; palette: ChartPalette } => ({ interval, timeZone: zone, palette });

  const renderLegend = (): void => {
    const i = hovering >= 0 && hovering < bars.length ? hovering : bars.length - 1;
    legend.render({
      symbol,
      intervalLabel: intervalTitle(interval),
      legend: legendFor(bars, i, interval, { timeZone: zone }),
      indicators: i < 0 ? [] : indicators.legendLines(i),
    });
  };

  const indexOfTime = (t: number): number => {
    let lo = 0;
    let hi = bars.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const v = bars.time[mid] ?? Number.NaN;
      if (v === t) return mid;
      if (v < t) lo = mid + 1;
      else hi = mid - 1;
    }
    return -1;
  };

  const onLegendMove = (param: MouseEventParams): void => {
    if (disposed) return;
    const t = typeof param.time === "number" ? param.time : null;
    hovering = t === null ? -1 : indexOfTime(t);
    renderLegend();
  };
  chart.subscribeCrosshairMove(onLegendMove);

  // ---- drawing layer -------------------------------------------------------------------------
  let layer: DrawingLayer | null = null;
  const syncHistory = (): void => {
    topBar.update({ canUndo: layer?.canUndo() ?? false, canRedo: layer?.canRedo() ?? false });
  };
  const drawingContext = (): { figi: string; scope: ScopeClass; mode: PriceAdjustmentMode } => ({ figi, scope: scopeOf(interval), mode: adjustment });
  const createLayer = (): void => {
    if (disposed) return;
    const host: DrawingLayerHost = {
      chart,
      series,
      plotEl,
      toolbarEl: toolsEl,
      getBars: () => bars,
      getInterval: () => interval,
      getPalette: () => palette,
      getSeriesKind: () => (isCandleType(seriesType) ? "ohlc" : "value"),
      store: store(),
      statement: (lead, rest) => setStatement("layer", lead, rest, 6_000),
      onHistoryChange: () => syncHistory(),
      zoomReset: () => {
        if (disposed) return;
        range = defaultRange(mode, interval);
        topBar.update({ range });
        applyRangeSelection();
        // A user action: the reset range is published to the link group (§4.4.3).
        link.publishCurrent(mountKey(range, interval));
      },
    };
    try {
      const created = createDrawingLayer(host);
      layer = created;
      created.setVisible(visible);
      created.setMagnet(settingsCache.magnet ?? "off");
      void created.setContext(drawingContext()).then(() => syncHistory());
    } catch {
      layer = null;
      log.warn("chart drawing layer unavailable", { code: mode });
    }
  };
  // Full redraw of the main series and indicators from `bars`.
  const drawAll = (): void => {
    const eff = effectiveChartType(requestedType, bars);
    if (eff !== seriesType) rebuildSeries(eff);
    else series.applyOptions(mainSeriesOptions(seriesType, palette, firstClose()) as never);
    series.setData(toSeriesData(bars, seriesType) as never);
    updateLastLine();
    const stmts = indicators.set(active, bars, indCtx());
    setStatement("indicator", stmts[0] ?? null);
    topBar.update({ chartType: eff, closeOnly: closeOnly(bars) });
    renderLegend();
    // GIP/GIP5: live quotes can fill a buffer that loaded empty.
    if (bars.length > 0) setStatement("empty", null);
  };

  // ---- link ----------------------------------------------------------------------------------
  const link: LinkWiring = wireLink({
    chart,
    getSeries: () => (bars.length > 0 ? series : null),
    getBars: () => (bars.length > 0 ? bars : null),
    getScope: (): ScopeClass => scopeOf(interval),
    getPeriod: (): LinkPeriod => (interval === "W" || interval === "M" ? interval : scopeOf(interval) === "D" ? "D" : "I"),
    getGroup: () => ctx.tickerGroup,
    isEnabled: () => linkOn,
    isVisible: () => visible,
  });

  // ---- range ---------------------------------------------------------------------------------
  // autoSize lays the chart out after the first ResizeObserver callback: a range applied while the
  // plot is still 0 px wide is dropped by the chart, so the selection is applied again once it has a width.
  let sized = false;
  const onSizeChange = (width: number): void => {
    if (sized || !(width > 0)) return;
    sized = true;
    applyRangeSelection();
    // The local default must not override a group range applied on mount (§4.4.3 "On mount").
    link.resync();
  };
  chart.timeScale().subscribeSizeChange(onSizeChange);
  function applyRangeSelection(): void {
    const n = bars.length;
    if (n < 2) return;
    const ts = chart.timeScale();
    if (range === "MAX") {
      link.programmatic(() => ts.fitContent());
      return;
    }
    const last = bars.time[n - 1] ?? 0;
    let i0 = 0;
    if ((range === "1D" || range === "5D") && isIntraday()) {
      i0 = n - lastSessions(bars, range === "1D" ? 1 : 5, zone).length;
    } else if (range === "1D" || range === "5D") {
      i0 = n - (range === "1D" ? 2 : 5);
    } else {
      const d = new Date(last * 1000);
      let from: number;
      if (range === "YTD") from = Date.UTC(d.getUTCFullYear(), 0, 1) / 1000;
      else {
        const months = range === "1M" ? 1 : range === "3M" ? 3 : range === "6M" ? 6 : range === "1Y" ? 12 : 60;
        from = Date.UTC(d.getUTCFullYear(), d.getUTCMonth() - months, d.getUTCDate()) / 1000;
      }
      while (i0 < n - 1 && (bars.time[i0] ?? 0) < from) i0++;
    }
    i0 = Math.max(0, Math.min(i0, n - 2));
    const from = bars.time[i0] ?? 0;
    link.programmatic(() => ts.setVisibleRange({ from: from as Time, to: last as Time }));
  }

  // ---- freshness -----------------------------------------------------------------------------
  const report = (): void => {
    if (disposed) return;
    const metas: FreshnessMeta[] = [];
    if (historyMeta !== null) metas.push(historyMeta);
    if (quoteMeta !== null) metas.push(silent ? { ...quoteMeta, code: "S" } : quoteMeta);
    const w = worstFreshness(metas);
    if (w !== null) ctx.onFreshnessChange(w);
  };

  const titleSuffix = (): void => {
    const personal = personalUse ? ` · ${PERSONAL_USE_LABEL}` : "";
    panelHost?.setTitleSuffix(`${intervalTitle(interval)} · ${ADJUSTMENT_LABELS[adjustment]}${personal}`);
  };

  // ---- history load --------------------------------------------------------------------------
  const nowMs = (): number => (frozen ? DEMO_INSTANT_MS : Date.now());

  /** GIP/GIP5: the last 1 / 5 exchange-local sessions of `b`. */
  const sessionSlice = (b: Bars): Bars => (mode === "GIP" ? lastSessions(b, 1, zone) : mode === "GIP5" ? lastSessions(b, 5, zone) : b);

  /** Re-runs the zone-dependent pipeline: GIP/GIP5 session slicing (history + live bars), the
   *  indicators (VWAP session keys), the legend and the intraday 1D/5D range. */
  const rerunZone = (): void => {
    zoneDirty = false;
    if (mode !== "G" && buffer !== null && history !== null) {
      foldPending();
      buffer = new BarBuffer(sessionSlice(mergeLive(history, buffer.view())));
      foldedFrom = Number.POSITIVE_INFINITY;
      foldedIntoEmpty = false;
      bars = buffer.view();
      hovering = -1;
      drawAll();
      setStatement("empty", bars.length === 0 && !statements.has("error") ? NO_BARS_LEAD : null, NO_BARS_REST);
    } else rebuildIndicators();
    if (isIntraday()) {
      applyRangeSelection();
      // A group range applied on mount still wins over the local default (§4.4.3 "On mount").
      link.resync();
    }
  };

  const applyZone = (next: string): void => {
    if (disposed || next === zone) return;
    zone = next;
    chart.applyOptions(timeOptions() as never);
    if (!loaded) return;
    if (!visible) zoneDirty = true;
    else rerunZone();
  };

  /** The exchange MIC from the real hub's C1 ref.profile (never demo-served: it only sets the zone). */
  /** The exchange zone from the C1 ref.profile (D1: the MIC of real identity data, as DES does). Outside
   *  demo mode it asks the real hub directly, so an empty mock answer cannot switch the chart to demo;
   *  in demo mode it asks the DEMO adapter, which serves the profile fixture for this FIGI. */
  let demoProfileAsked = false;
  const loadProfileZone = async (demo: boolean): Promise<void> => {
    let mic: string | null;
    try {
      const buf = await queryDataset(demo ? hub : ctx.dataHub, DATASET_PROFILE, figi, {}, new Date(nowMs()).toISOString());
      if (disposed || buf.byteLength === 0) return;
      const p = decodeProfile(buf);
      if (p === null) return;
      mic = p.exchangeMic;
    } catch (err) {
      if (disposed) return;
      // No profile source yet (v0.1 has no C1 dataset backend) is expected, not a warning; the zone
      // stays the exchange default. Any other rejection is a real failure.
      if (isNotReady(err)) log.debug("chart profile not available yet", { code: mode });
      else log.warn("chart profile unavailable", { code: mode, kind: errKind(err) });
      return;
    }
    if (disposed || isDemoStateMode(hub, frozen) !== demo) return;
    zoneFromProfile = true;
    applyZone(micTimeZone(mic) ?? "UTC");
  };

  const request = (want: ChartInterval): OhlcvArrowQuery => {
    const endMs = nowMs();
    const endNs = BigInt(Math.floor(endMs)) * 1_000_000n;
    let startNs: bigint;
    if (mode !== "G") startNs = endNs - BigInt(14 * 86_400) * 1_000_000_000n;
    else if (scopeOf(want) === "I") {
      const step = want === "1m" ? 60 : want === "5m" ? 300 : want === "15m" ? 900 : want === "30m" ? 1800 : want === "1h" ? 3600 : 14_400;
      startNs = endNs - BigInt(step * MAX_BARS) * 1_000_000_000n;
    } else startNs = 0n;
    const base = { kind: "ohlcv" as const, figi, startNs, endNs, mode: adjustment, asOfUtc: new Date(endMs).toISOString() };
    if (want === "D") return base;
    const l = parseListing(symbol);
    const listing = l !== null && l.exchange !== null ? { ticker: l.ticker, exchange: l.exchange } : undefined;
    return { ...base, interval: toOhlcvInterval(want), ...(listing !== undefined ? { listing } : {}) };
  };

  /** Fetches the history; sets `seen.demo` when any buffer it used is a demo fixture. */
  const fetchBars = async (seen: { demo: boolean; personal: boolean }): Promise<Bars> => {
    const query = async (q: OhlcvArrowQuery): Promise<ArrayBuffer> => {
      const buf = await hub.queryArrowBatch(q);
      if (hub.isDemoBuffer(buf)) seen.demo = true;
      else if (isPersonalUseArrow(buf)) seen.personal = true;
      return buf;
    };
    if (mode !== "G") {
      const want = interval;
      try {
        const buf = await query(request(want));
        intradayReason = intradayStatusReason(buf);
        return decodeOhlcvArrow(buf);
      } catch (err) {
        if (!isIntervalRejection(err)) throw err;
        // A3.5: without a host-served listing GIP keeps its explicit, labelled DEMO history.
        explicitDemo = true;
        showDemo();
        return decodeOhlcvArrow(demoOhlcv(figi, toOhlcvInterval(want), { symbol, mode: adjustment }));
      }
    }
    const want = interval;
    const resample = (want === "W" || want === "M") && c2 === "no";
    if (!resample) {
      try {
        return decodeOhlcvArrow(await query(request(want)));
      } catch (err) {
        if (!isIntervalRejection(err) || want === "D") throw err;
        // §4.1 C2 fallback: G offers only D, W and M; W and M are built from daily bars.
        c2 = "no";
        intervals = ["D", "W", "M"];
        if (scopeOf(want) === "I") interval = "D";
        topBar.update({ intervals, interval });
      }
    }
    const daily = decodeOhlcvArrow(await query(request("D")));
    if (interval === "W" || interval === "M") return resampleBars(daily, interval);
    return daily;
  };

  async function load(reason: "mount" | "interval" | "adjustment" | "template" | "sync"): Promise<void> {
    const seq = ++loadSeq;
    const intervalAtStart = interval;
    panelHost?.setBusy(true);
    setStatement("error", null);
    let next: Bars;
    const seen = { demo: false, personal: false };
    try {
      next = await fetchBars(seen);
    } catch (err) {
      if (seq !== loadSeq || disposed) return;
      if (errKind(err) === "adjustment_unavailable" && adjustment !== "Raw") {
        setStatement("adjustment", ADJUSTMENT_UNAVAILABLE_LEAD, ADJUSTMENT_UNAVAILABLE_REST);
        adjustment = "Raw";
        topBar.update({ adjustment });
        // Awaited, so the caller (the mount, then the host sync) sees the bars this reload draws.
        await load(reason);
        return;
      }
      log.warn("chart history unavailable", { code: mode, kind: errKind(err) });
      setStatement("error", HISTORY_UNAVAILABLE_LEAD, HISTORY_UNAVAILABLE_REST);
      next = allocBars(0);
    }
    if (seq !== loadSeq || disposed) return;
    // Demo mode is known only now (a mock hub answered): its zone comes from the directory, by FIGI.
    if (!zoneFromProfile && isDemoStateMode(hub, frozen)) {
      const dz = demoZone();
      if (dz !== zone) {
        zone = dz;
        chart.applyOptions(timeOptions() as never);
      }
      // The demo profile fixture names the exchange even for a placeholder FIGI (shell mock path).
      if (!demoProfileAsked) {
        demoProfileAsked = true;
        void loadProfileZone(true);
      }
    }
    if (mode !== "G") {
      history = capBars(next, MAX_BARS);
      buffer = new BarBuffer(sessionSlice(history));
      foldedFrom = Number.POSITIVE_INFINITY;
      foldedIntoEmpty = false;
      next = buffer.view();
    } else next = capBars(next, MAX_BARS);
    bars = next;
    loaded = true;
    zoneDirty = false;
    hovering = -1;
    chart.applyOptions({ timeScale: { timeVisible: isIntraday() } } as never);
    drawAll();
    const why = mode !== "G" && bars.length === 0 ? intradayEmpty(intradayReason) : null;
    if (why !== null) setStatement("empty", why.lead, why.rest);
    else setStatement("empty", bars.length === 0 && !statements.has("error") ? NO_BARS_LEAD : null, NO_BARS_REST);
    // An intraday interval the source cannot serve fell back to daily (§4.1 C2): the range default
    // follows the interval actually drawn, so EOD data never opens on a 1D/5D slice of two bars.
    if ((reason !== "mount" && reason !== "adjustment" && reason !== "sync") || interval !== intervalAtStart) {
      range = defaultRange(mode, interval);
    }
    topBar.update({ range, interval, intervals, adjustment });
    applyRangeSelection();
    link.afterLoad(mountKey(range, interval));
    // The label follows the data drawn now: a demo-served history (a cold-start `not_ready` fallback
    // included), GIP's explicit demo history or demo quotes. Real bars re-read after a fallback drop it.
    const demo = seen.demo || explicitDemo || quoteMeta?.sourceProvider === "demo";
    personalUse = seen.personal && !seen.demo && !explicitDemo;
    const updatedAtUtc = new Date(nowMs()).toISOString();
    historyMeta =
      seen.demo || explicitDemo
        ? demoMeta()
        : personalUse
          ? { code: "*", sourceProvider: PERSONAL_USE_SOURCE, updatedAtUtc, entitlementNote: PERSONAL_USE_NOTE }
          : { code: "*", sourceProvider: "datahub", updatedAtUtc };
    if (demo) showDemo();
    else hideDemo();
    report();
    titleSuffix();
    if (layer === null) createLayer();
    else void layer.setContext(drawingContext()).then(() => syncHistory());
    panelHost?.setBusy(false);
    // G listens too: its freshness and the quote-silence dimming of the last-price tag (§4.4 States, D5).
    void subscribeQuotes();
    // D3: the host's first fetch finished after this request's `asOfUtc` (now), so it withheld the bars;
    // re-ask shortly with a fresh cutoff (bounded).
    if (mode !== "G" && intradayReason === "NOT_KNOWN_AS_OF" && notKnownRetries < INTRADAY_RETRY_MAX) {
      notKnownRetries += 1;
      const t = setTimeout(() => {
        timers.delete(t);
        if (!disposed) void load("sync");
      }, INTRADAY_RETRY_MS);
      timers.add(t);
    } else if (intradayReason !== "NOT_KNOWN_AS_OF") notKnownRetries = 0;
  }

  // ---- live quotes (GIP/GIP5 forming bar; G freshness) ----------------------------------------------------------------
  const clearSilence = (): void => {
    if (silenceTimer === undefined) return;
    clearTimeout(silenceTimer);
    timers.delete(silenceTimer);
    silenceTimer = undefined;
  };
  const armSilence = (): void => {
    clearSilence();
    if (!visible || disposed || quoteMeta === null) return;
    if (frozen && quoteMeta.sourceProvider === "demo") return;
    const t = setTimeout(() => {
      timers.delete(t);
      silenceTimer = undefined;
      if (disposed) return;
      silent = true;
      root.classList.add("is-silent");
      if (bars.length > 0 && visible) updateLastLine();
      else dirty = true;
      report();
    }, QUOTE_SILENCE_MS);
    silenceTimer = t;
    timers.add(t);
  };

  const scheduleFrame = (): void => {
    if (rafId !== null || disposed || !visible) return;
    rafId = requestAnimationFrame(() => {
      rafId = null;
      frame();
    });
  };

  const onQuote = (buf: ArrayBuffer, meta: FreshnessMeta): void => {
    if (disposed) return;
    let rows: QuoteRow[];
    try {
      rows = decodeQuoteRows(buf);
    } catch {
      log.warn("chart quote batch unreadable", { code: mode });
      return;
    }
    // A frame without a quote (the hub's initial status of a topic that never had data: STALE, epoch
    // time) carries no price: it must not set the freshness of the drawn history (DES does the same).
    if (rows.length === 0) return;
    if (meta.sourceProvider === "demo") showDemo();
    for (const r of rows) pendingRows.push(r);
    // Hidden (no paint) or a large backlog: fold into the bar buffer now, defer only the paint. No
    // quote is ever dropped, so every minute bar and its volume delta survive (§4.2, §4.4).
    if (!visible || pendingRows.length > PENDING_FOLD_ROWS) foldPending();
    quoteMeta = { ...meta };
    if (silent) {
      silent = false;
      root.classList.remove("is-silent");
    }
    dirty = true;
    armSilence();
    scheduleFrame();
  };

  async function subscribeQuotes(): Promise<void> {
    if (quoteSubscribed || disposed) return;
    quoteSubscribed = true;
    try {
      const unsub = await hub.subscribeTopic(`market:quote:${figi}`, onQuote);
      if (disposed) {
        void unsub().catch(() => undefined);
        return;
      }
      quoteUnsub = unsub;
    } catch (err) {
      log.warn("chart quote subscription failed", { code: mode, kind: errKind(err) });
    }
  }

  /** Folds the pending quote rows into the forming 1-minute bars (GIP/GIP5); G only drops them (its
   *  daily history is not rebuilt from quotes). Records what changed for the next paint. */
  function foldPending(): void {
    const buf = buffer;
    const rows = pendingRows;
    pendingRows = [];
    if (buf === null) return;
    for (const r of rows) {
      const price = r.last;
      const tsSec = r.tsNs / 1e9;
      if (!Number.isFinite(price) || !Number.isFinite(tsSec)) continue;
      let dv = Number.NaN;
      if (Number.isFinite(r.volume)) {
        if (Number.isFinite(prevCumVolume) && r.volume >= prevCumVolume) dv = r.volume - prevCumVolume;
        prevCumVolume = r.volume;
      }
      const step = mode === "G" ? 60 : intervalSeconds(interval);
      const bucket = Math.floor(tsSec / step) * step;
      const n = buf.n;
      const lastT = n > 0 ? (buf.time[n - 1] ?? Number.NaN) : Number.NaN;
      if (n === 0 || bucket > lastT) {
        if (n === 0 && !Number.isFinite(foldedFrom)) foldedIntoEmpty = true;
        buf.push(bucket, price, price, price, price, dv);
        foldedFrom = Math.min(foldedFrom, buf.n - 1);
      } else if (bucket === lastT) {
        const i = n - 1;
        const h = buf.high[i] ?? Number.NaN;
        const l = buf.low[i] ?? Number.NaN;
        buf.high[i] = Number.isFinite(h) ? Math.max(h, price) : price;
        buf.low[i] = Number.isFinite(l) ? Math.min(l, price) : price;
        if (!Number.isFinite(buf.open[i] ?? Number.NaN)) buf.open[i] = price;
        buf.close[i] = price;
        if (Number.isFinite(dv)) {
          const v = buf.volume[i] ?? Number.NaN;
          buf.volume[i] = Number.isFinite(v) ? v + dv : dv;
        }
        foldedFrom = Math.min(foldedFrom, i);
      }
    }
  }

  /** One rAF: folds the pending quotes into the forming 1-minute bar and redraws once. */
  function frame(): void {
    if (disposed || !visible || !dirty) return;
    dirty = false;
    const buf = buffer;
    foldPending();
    if (buf === null) {
      // G: a quote only refreshes freshness and the last-price tag.
      if (bars.length > 0) updateLastLine();
      report();
      return;
    }
    const changedFrom = foldedFrom;
    const before = foldedIntoEmpty ? 0 : buf.n;
    foldedFrom = Number.POSITIVE_INFINITY;
    foldedIntoEmpty = false;
    if (!Number.isFinite(changedFrom)) {
      if (bars.length > 0) updateLastLine();
      report();
      return;
    }
    bars = buf.view();
    if (effectiveChartType(requestedType, bars) !== seriesType || before === 0) {
      drawAll();
    } else {
      const data = toSeriesData(bars, seriesType);
      for (let i = Math.max(0, data.length - (bars.length - changedFrom)); i < data.length; i++) {
        const item = data[i];
        if (item !== undefined) series.update(item as never);
      }
      updateLastLine();
      indicators.update(bars, indCtx(), changedFrom);
      if (hovering < 0) renderLegend();
    }
    report();
  }

  // ---- chart type, indicators, templates -----------------------------------------------------
  function setChartType(t: ChartType): void {
    if (disposed) return;
    requestedType = t;
    const eff = effectiveChartType(t, bars);
    topBar.update({ chartType: eff });
    if (eff === seriesType) return;
    rebuildSeries(eff);
    series.setData(toSeriesData(bars, seriesType) as never);
    if (bars.length > 0) updateLastLine();
  }

  const track = (h: { close(): void }): void => {
    popovers.add(h);
  };

  const rebuildIndicators = (): void => {
    const stmts = indicators.set(active, bars, indCtx());
    setStatement("indicator", stmts[0] ?? null);
    renderLegend();
  };

  function openIndicators(anchor: HTMLElement): void {
    track(
      openIndicatorsMenu(anchor, {
        interval,
        active,
        onAdd: (id: IndicatorId) => {
          active = [...active, { uid: `ind-${++uidSeq}`, id, params: defaultParams(id) }];
          rebuildIndicators();
        },
        onRemove: (uid) => {
          active = active.filter((a) => a.uid !== uid);
          rebuildIndicators();
        },
        onSettings: (uid, at) => {
          const a = active.find((x) => x.uid === uid);
          if (a === undefined) return;
          track(
            openIndicatorSettings(at, {
              active: a,
              onApply: (params: IndicatorParams) => {
                active = active.map((x) => (x.uid === uid ? { ...x, params } : x));
                rebuildIndicators();
              },
              onRemove: () => {
                active = active.filter((x) => x.uid !== uid);
                rebuildIndicators();
              },
            }),
          );
        },
      }),
    );
  }

  const currentTemplate = (): ChartTemplateV1 => ({
    v: 1,
    interval,
    chartType: chartTypeToTemplate(requestedType),
    indicators: active.map((a) => ({ id: a.id, params: { ...a.params } })),
    adjustment,
  });

  async function saveTemplate(name: string): Promise<void> {
    if (disposed) return;
    try {
      await templates.save(name, currentTemplate());
      if (disposed) return;
      templateName = name;
      topBar.update({ templateName });
      setStatement("template", "Template saved.", undefined, 2_000);
    } catch {
      log.warn("chart template save failed");
      setStatement("template", "Template not saved.", "The state store rejected the write.");
    }
  }

  function openSaveAs(anchor: HTMLElement): void {
    if (disposed) return;
    track(openSaveAsPopover(anchor, { initial: templateName ?? "", onSave: (name) => void saveTemplate(name) }));
  }

  async function openLoad(anchor: HTMLElement): Promise<void> {
    if (disposed) return;
    const names = await templates.names();
    if (disposed) return;
    track(openLoadMenu(anchor, names, templateName, (name) => void loadTemplate(name)));
  }

  async function openManage(anchor: HTMLElement): Promise<void> {
    if (disposed) return;
    const names = await templates.names();
    if (disposed) return;
    track(
      openManagePopover(anchor, names, (name) => {
        void templates.remove(name).catch(() => log.warn("chart template delete failed"));
        if (templateName === name) {
          templateName = null;
          topBar.update({ templateName });
        }
      }),
    );
  }

  /** Loads and applies a stored template (§4.4: unknown ids dropped, params clamped, with statements). */
  async function loadTemplate(name: string): Promise<void> {
    if (disposed) return;
    let res: TemplateValidation | null;
    try {
      res = await templates.load(name);
    } catch {
      res = null;
    }
    if (disposed) return;
    if (res === null || res.template === null) {
      setStatement("template", "Template not loaded.", res?.statements[0] ?? "It could not be read.");
      return;
    }
    applyTemplate(res.template, res.statements);
    templateName = name;
    topBar.update({ templateName });
  }

  function applyTemplate(t: ChartTemplateV1, notes: readonly string[]): void {
    const msgs = [...notes];
    let reload = false;
    if (t.interval !== interval) {
      if (intervals.includes(t.interval)) {
        interval = t.interval;
        reload = true;
      } else msgs.push(`Interval ${t.interval} is not available here; kept ${interval}.`);
    }
    if (t.adjustment !== adjustment) {
      adjustment = t.adjustment;
      reload = true;
    }
    active = t.indicators.filter((x) => getIndicator(x.id) !== undefined).map((x) => ({ uid: `ind-${++uidSeq}`, id: x.id, params: { ...x.params } }));
    const type = chartTypeFromTemplate(t.chartType);
    topBar.update({ adjustment, interval });
    const [first, ...rest] = msgs;
    setStatement("template", first ?? null, rest.length > 0 ? rest.join(" ") : undefined);
    if (reload) {
      requestedType = type;
      void load("template");
    } else {
      setChartType(type);
      rebuildIndicators();
    }
  }

  // ---- fullscreen, snapshot, export ----------------------------------------------------------
  function fullscreen(): void {
    if (ctx.requestMaximize !== undefined) {
      ctx.requestMaximize();
      return;
    }
    const doc = document as Document & { fullscreenElement?: Element | null; exitFullscreen?: () => Promise<void> };
    if (doc.fullscreenElement === root && typeof doc.exitFullscreen === "function") {
      void doc.exitFullscreen().catch(() => undefined);
      return;
    }
    const el = root as HTMLElement & { requestFullscreen?: () => Promise<void> };
    if (typeof el.requestFullscreen === "function") void el.requestFullscreen().catch(() => log.warn("chart fullscreen refused", { code: mode }));
  }

  const pngBlob = (): Promise<Blob | null> =>
    new Promise((resolve) => {
      try {
        const canvas = chart.takeScreenshot();
        // A failed or empty capture is never handed on as a 0-byte PNG.
        canvas.toBlob((b) => resolve(b !== null && b.size > 0 ? b : null), "image/png");
      } catch {
        resolve(null);
      }
    });

  async function snapshot(): Promise<void> {
    const blob = await pngBlob();
    if (disposed) return;
    if (blob === null) {
      setStatement("snapshot", SNAPSHOT_FAILED_LEAD, SNAPSHOT_FAILED_REST, SNAPSHOT_CONFIRM_MS);
      return;
    }
    const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    const Item = (globalThis as { ClipboardItem?: new (items: Record<string, Blob>) => ClipboardItem }).ClipboardItem;
    if (clip !== undefined && typeof clip.write === "function" && Item !== undefined) {
      try {
        await clip.write([new Item({ "image/png": blob })]);
        if (!disposed) setStatement("snapshot", SNAPSHOT_COPIED_LEAD, SNAPSHOT_COPIED_REST, SNAPSHOT_CONFIRM_MS);
        return;
      } catch {
        log.warn("chart snapshot clipboard write refused", { code: mode });
      }
    }
    if (!disposed) setStatement("snapshot", SNAPSHOT_NO_CLIPBOARD_LEAD, SNAPSHOT_NO_CLIPBOARD_REST, SNAPSHOT_CONFIRM_MS);
  }

  const visibleSlice = (): [number, number] => {
    const r = chart.timeScale().getVisibleLogicalRange();
    if (r === null) return [0, bars.length];
    const from = Math.max(0, Math.ceil(Number(r.from)));
    const to = Math.min(bars.length, Math.floor(Number(r.to)) + 1);
    return to > from ? [from, to] : [0, bars.length];
  };

  const fileBase = (): string => `${(symbol || "chart").replace(/[^A-Za-z0-9._-]+/g, "_")}-${intervalTitle(interval)}`;

  /** Options → Export (Panel Host): PNG via takeScreenshot, CSV = the visible bars. */
  async function exportAs(format: ExportFormat): Promise<ExportResult> {
    if (format === "png") {
      const blob = await pngBlob();
      // The Panel Host shows an error for a rejected export.
      if (blob === null) throw new Error(PNG_CAPTURE_FAILED);
      return { filename: `${fileBase()}.png`, mime: "image/png", data: blob };
    }
    const [from, to] = visibleSlice();
    return { filename: `${fileBase()}.csv`, mime: "text/csv", data: barsToCsv(bars, from, to, { dateOnly: scopeOf(interval) === "D" }) };
  }

  // ---- settings (Panel Host) -----------------------------------------------------------------
  const writeLink = async (on: boolean): Promise<void> => {
    try {
      if (on) await store().delete(LINK_NS, ctx.panelId);
      else await store().put(LINK_NS, ctx.panelId, LINK_OFF_JSON);
    } catch {
      log.warn("chart link toggle not stored");
    }
  };

  const writeSettings = async (): Promise<void> => {
    try {
      await store().put(SETTINGS_NS, ctx.panelId, JSON.stringify(settingsCache));
    } catch {
      log.warn("chart settings not stored");
    }
  };

  const renderSettings = (el: HTMLElement): (() => void) => {
    const parts: { destroy(): void }[] = [];
    const wrap = document.createElement("div");
    wrap.className = "chart-settings";
    const row = (label: string, control: HTMLElement): void => {
      const r = document.createElement("div");
      r.className = "chart-settings__row";
      const l = document.createElement("span");
      l.className = "chart-settings__label";
      l.textContent = label;
      r.append(l, control);
      wrap.append(r);
    };
    if (mode === "G") {
      const iv = Select<ChartInterval>({
        options: intervals.map((i) => ({ value: i, label: i })),
        value: settingsCache.interval ?? "D",
        label: "Default interval",
        onChange: (v) => {
          settingsCache = { ...settingsCache, interval: v };
          void writeSettings();
        },
      });
      parts.push(iv);
      row("Default interval", iv.el);
    }
    const ct = Select<ChartType>({
      options: SERIES_TYPES.map((c) => ({ value: c.id, label: c.label })),
      value: settingsCache.chartType ?? "candles",
      label: "Default chart type",
      onChange: (v) => {
        settingsCache = { ...settingsCache, chartType: v };
        void writeSettings();
      },
    });
    parts.push(ct);
    row("Default chart type", ct.el);
    const mg = Select<MagnetDefault>({
      options: [
        { value: "off", label: "Off" },
        { value: "weak", label: "Weak" },
        { value: "strong", label: "Strong" },
      ],
      value: settingsCache.magnet ?? "off",
      label: "Magnet default",
      onChange: (v) => {
        settingsCache = { ...settingsCache, magnet: v };
        void writeSettings();
      },
    });
    parts.push(mg);
    row("Magnet default", mg.el);
    const cb = Checkbox({
      checked: linkOn,
      label: LINK_TOGGLE_LABEL,
      onChange: (on) => {
        linkOn = on;
        void writeLink(on);
        if (on) link.applyGroupRange();
        else chart.clearCrosshairPosition();
      },
    });
    cb.el.classList.add("chart-settings__link");
    parts.push(cb);
    wrap.append(cb.el);
    el.append(wrap);
    return () => {
      for (const p of parts) p.destroy();
      wrap.remove();
    };
  };

  const help = (): { summary: string; sections: { title: string; body: string }[] } => ({
    summary:
      mode === "G"
        ? "Price chart with drawing tools, indicators and templates."
        : `Intraday chart of ${mode === "GIP" ? "one session" : "five sessions"} of 1-minute bars; the last bar forms from live quotes.`,
    sections: [
      { title: "Drawing tools", body: DRAWING_TOOLS.map((t) => `${t.label} (${t.shortcut})`).join(" · ") },
      {
        title: "Keys",
        body: "← / → pan one bar · + / − zoom · Home / End first / last bar · Alt+S snapshot · Esc cancels a drawing or clears the selection · Delete removes the selection · Ctrl+Z / Ctrl+Shift+Z undo / redo drawings.",
      },
    ],
  });

  if (panelHost !== undefined) {
    panelHost.setExportHandler((f) => exportAs(f), ["png", "csv"]);
    panelHost.setSettingsRenderer(renderSettings);
    panelHost.setHelp(help());
    titleSuffix();
  }

  // ---- keyboard ------------------------------------------------------------------------------
  const isEditable = (t: EventTarget | null): boolean => {
    const el = t as HTMLElement | null;
    if (el === null || typeof el.closest !== "function") return false;
    return el.closest("input, textarea, select, [contenteditable='true']") !== null;
  };

  const shiftLogical = (fn: (from: number, to: number) => { from: number; to: number } | null): void => {
    const ts = chart.timeScale();
    const r = ts.getVisibleLogicalRange();
    if (r === null) return;
    const next = fn(Number(r.from), Number(r.to));
    if (next !== null) ts.setVisibleLogicalRange(next as never);
  };

  const onKey = (ev: KeyboardEvent): void => {
    if (disposed || ev.defaultPrevented) return;
    if (layer !== null && layer.handleKey(ev)) {
      ev.preventDefault();
      ev.stopPropagation();
      syncHistory();
      return;
    }
    if (isEditable(ev.target) || topBar.el.contains(ev.target as Node)) return;
    const mod = ev.ctrlKey || ev.metaKey;
    let handled = true;
    if (ev.altKey && !mod && !ev.shiftKey && (ev.code === "KeyS" || ev.key === "s" || ev.key === "S")) void snapshot();
    else if (mod || ev.altKey) handled = false;
    else if (ev.key === "ArrowLeft" && !ev.shiftKey) shiftLogical((a, b) => ({ from: a - 1, to: b - 1 }));
    else if (ev.key === "ArrowRight" && !ev.shiftKey) shiftLogical((a, b) => ({ from: a + 1, to: b + 1 }));
    else if (ev.key === "+" || ev.key === "=") shiftLogical((a, b) => ({ from: b - Math.max(2, (b - a) * 0.8), to: b }));
    else if (ev.key === "-" || ev.key === "_") shiftLogical((a, b) => ({ from: b - (b - a) * 1.25, to: b }));
    else if (ev.key === "Home" && !ev.shiftKey) shiftLogical((a, b) => ({ from: 0, to: b - a }));
    else if (ev.key === "End" && !ev.shiftKey) chart.timeScale().scrollToRealTime();
    else handled = false;
    if (handled) {
      ev.preventDefault();
      ev.stopPropagation();
    }
  };
  root.addEventListener("keydown", onKey);

  // ---- theme ---------------------------------------------------------------------------------
  const repaint = (): void => {
    if (disposed) return;
    paletteRead = readChartPalette({ warned });
    palette = paletteRead.palette;
    chart.applyOptions(chartOptions() as never);
    series.applyOptions(mainSeriesOptions(seriesType, palette, firstClose()) as never);
    if (lastLine !== null) lastLine.applyOptions(lastLineOptions(bars, palette, silent) as never);
    indicators.repaint(palette);
    layer?.repaint();
    setStatement("theme", paletteRead.unavailable ? THEME_UNAVAILABLE_TEXT : null);
  };
  const theme = watchTheme(repaint);
  if (paletteRead.unavailable) setStatement("theme", THEME_UNAVAILABLE_TEXT);

  // ---- mount sequence ------------------------------------------------------------------------
  const readPanelState = async (): Promise<void> => {
    try {
      const st = store();
      const [linkRaw, settingsRaw] = await Promise.all([st.get(LINK_NS, ctx.panelId), st.get(SETTINGS_NS, ctx.panelId)]);
      linkOn = !(typeof linkRaw === "string" && /"on"\s*:\s*false/.test(linkRaw));
      settingsCache = parseSettings(settingsRaw);
      layer?.setMagnet(settingsCache.magnet ?? "off");
    } catch {
      log.warn("chart panel settings unreadable");
    }
  };
  /** SPEC-0006 A4.2 (X-06-A4-3): outside demo mode, G asks the host to sync this listing's daily
   *  bars once per mount (a symbol change remounts) and re-reads storage on `completed`/`fresh`,
   *  asking again while storage or the host is still starting. A failure becomes a typed empty state
   *  only when no stored bar is drawn. */
  const syncFromHost = async (): Promise<void> => {
    // Gate on the real demo mode only: a panel restored at launch can be demo-served while storage is
    // still opening (`not_ready`), and that must not cancel the sync (the re-read then shows stored bars).
    if (mode !== "G" || disposed || typeof figi !== "string" || isDemoStateMode(hub, frozen) || explicitDemo) return;
    const res = await syncDailyBars(ctx.dataHub, figi, symbol, () => !disposed);
    if (disposed) return;
    if (res.kind === "reload") await load("sync");
    else if (res.kind === "error") {
      log.info("chart host sync unavailable", { code: res.code });
      if (bars.length === 0) setStatement("error", res.lead, res.rest);
    }
  };
  const start = async (): Promise<void> => {
    if (!frozen) {
      void loadProfileZone(false);
      // Outside the frozen demo workspace the store depends on whether the hub is the mock (demo state
      // is in memory, never C4 or localStorage), which is known only after the first history load.
      await load("mount");
      if (disposed) return;
      await readPanelState();
      if (disposed) return;
      if (settingsCache.chartType !== undefined && settingsCache.chartType !== requestedType) setChartType(settingsCache.chartType);
      if (mode === "G" && settingsCache.interval !== undefined && settingsCache.interval !== interval && intervals.includes(settingsCache.interval)) {
        interval = settingsCache.interval;
        // A settings-restored interval is part of the mount (§4.4.3 "On mount"), not a user change:
        // the chart applies the group's range instead of publishing its own.
        link.resetMount();
        await load("interval");
      }
      await syncFromHost();
      return;
    }
    await readPanelState();
    if (disposed) return;
    if (mode === "G" && settingsCache.interval !== undefined) {
      interval = settingsCache.interval;
      range = defaultRange(mode, interval);
    }
    if (settingsCache.chartType !== undefined) requestedType = settingsCache.chartType;
    topBar.update({ interval, range, chartType: requestedType });
    await load("mount");
  };
  void start();

  return {
    setVisible(next: boolean) {
      if (disposed || next === visible) return;
      visible = next;
      hub.setVisible(next);
      theme.setVisible(next);
      layer?.setVisible(next);
      link.setVisible(next);
      if (!next) {
        if (rafId !== null) {
          cancelAnimationFrame(rafId);
          rafId = null;
        }
        clearSilence();
      } else {
        armSilence();
        if (zoneDirty) rerunZone();
        if (dirty) scheduleFrame();
      }
    },
    unmount() {
      if (disposed) return;
      disposed = true;
      if (rafId !== null) cancelAnimationFrame(rafId);
      rafId = null;
      for (const t of timers) clearTimeout(t);
      timers.clear();
      if (quoteUnsub !== null) void quoteUnsub().catch(() => undefined);
      quoteUnsub = null;
      offDemo();
      hub.dispose();
      theme.dispose();
      link.dispose();
      for (const p of popovers) p.close();
      popovers.clear();
      root.removeEventListener("keydown", onKey);
      chart.unsubscribeCrosshairMove(onLegendMove);
      chart.timeScale().unsubscribeSizeChange(onSizeChange);
      if (layer !== null) {
        void layer.flush();
        layer.dispose();
        layer = null;
      }
      indicators.dispose();
      for (const s of statements.values()) s.destroy();
      statements.clear();
      if (panelHost !== undefined) {
        panelHost.setExportHandler(undefined);
        panelHost.setSettingsRenderer(undefined);
        panelHost.setHelp(undefined);
        panelHost.setTitleSuffix(undefined);
        panelHost.setBusy(false);
        if (demoShown) panelHost.setDemoData(false);
      }
      demoBadge?.destroy();
      topBar.destroy();
      legend.destroy();
      chart.remove();
      root.remove();
    },
  };
}

function mountEmpty(root: HTMLElement, ctx: WidgetMountContext): ChartHandle {
  const empty = EmptyState(missingSecurityText(ctx) ?? { lead: NO_SECURITY_LEAD, rest: NO_SECURITY_REST });
  root.append(empty.el);
  root.classList.add("is-empty");
  let gone = false;
  return {
    unmount() {
      if (gone) return;
      gone = true;
      empty.destroy();
      root.remove();
    },
    setVisible() {
      /* nothing runs while no security is selected */
    },
  };
}
