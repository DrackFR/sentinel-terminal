// DES price chart card (SPEC-0008 §4.3, §4.4.5): header PRICE CHART + Segmented "1 Year" |
// "Intraday" + shortcut chips G › N › NASK ›; body = Lightweight Charts candles with a volume
// histogram pane, dotted last-price line, last-price and volume tags on the right axis, month ticks.
// Every colour comes from chart/theme.ts; a theme change repaints once per rAF (hidden: on show).
// Intraday asks C2 for '1m'; the C2 interval rejection (A3.5) shows the explicit demo history.
// The card asks for SplitAdjusted bars; a hub that rejects the mode ({ kind: 'adjustment_unavailable' })
// is asked again for Raw bars, Raw is kept for this mount and the card says so (G's wording).
import { CandlestickSeries, ColorType, HistogramSeries, LineStyle, TickMarkType, createChart } from "lightweight-charts";
import type {
  CandlestickData,
  CandlestickSeriesPartialOptions,
  ChartOptions,
  DeepPartial,
  HistogramData,
  HistogramSeriesPartialOptions,
  IChartApi,
  ISeriesApi,
  Time,
  WhitespaceData,
} from "lightweight-charts";
import type { DataHubClient, OhlcvArrowQuery, OhlcvInterval, PriceAdjustmentMode, WidgetMountContext } from "../../../registry/contracts";
import { DemoBadge, Segmented, Statement } from "../../../ui";
import type { HostSyncResult } from "../data/host-sync";
import { h } from "../../../ui/types";
import { getLogger } from "../../../telemetry/logger";
import { decodeOhlcvArrow, isPersonalUseArrow } from "../chart/arrow_ohlcv_adapter";
import { PERSONAL_USE_LABEL, PERSONAL_USE_NOTE } from "../data/types";
import { ADJUSTMENT_UNAVAILABLE_LEAD, ADJUSTMENT_UNAVAILABLE_REST } from "../chart/widget";
import { formatBarDate } from "../chart/core/legend";
import { lastPriceRole, lastPricedIndex, toOhlcData, toVolumeData } from "../chart/core/series";
import type { ColorRole } from "../chart/core/series";
import type { Bars } from "../chart/core/types";
import { THEME_UNAVAILABLE_TEXT, readChartFont, readChartPalette, watchTheme } from "../chart/theme";
import type { ChartPalette, ThemeWatcher } from "../chart/theme";
import { demoOhlcv, isIntervalRejection } from "../data/demo-hub";
import { type Card, type Shortcut, card, shortcutChip } from "./common";

const log = getLogger("widgets.core");

export const PRICE_TITLE = "PRICE CHART";
export const PRICE_SHORTCUTS = ["G", "N", "NASK"] as const;
export type PriceRange = "1y" | "intraday";
export const PRICE_RANGES: readonly { readonly id: PriceRange; readonly label: string }[] = [
  { id: "1y", label: "1 Year" },
  { id: "intraday", label: "Intraday" },
];
export const PRICE_MODE: PriceAdjustmentMode = "SplitAdjusted";
export const NO_BARS_LEAD = "No bars in this range.";

const DAY_MS = 86_400_000;
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

/** The last priced daily bar of the 1-year history (the derived rows' fallback price). */
export interface LastClose {
  readonly close: number;
  /** The bar's time, ISO 8601 UTC (its known_at). */
  readonly timeUtc: string;
  /** The adjustment mode the bar was served in. */
  readonly mode: PriceAdjustmentMode;
  /** Served by a personal-use source (D5 label; owner decision 2026-12-09). */
  readonly personalUse?: boolean;
}

/** The error kind of a rejected hub query (`{ kind }`), or null. */
function errKind(err: unknown): string | null {
  return typeof err === "object" && err !== null && typeof (err as { kind?: unknown }).kind === "string" ? (err as { kind: string }).kind : null;
}

export function isAdjustmentRejection(err: unknown): boolean {
  return errKind(err) === "adjustment_unavailable";
}

export interface PriceCardOptions {
  readonly ctx: WidgetMountContext;
  readonly hub: DataHubClient;
  readonly figi: string;
  /** Symbol for the demo directory (the shell's mock FIGI is not a directory FIGI). */
  readonly symbol: string | undefined;
  /** The clock ("now" in ms; the demo instant when frozen). Read once per load: the request window's
   *  end, its as_of and its start all come from that one reading. */
  readonly now: () => number;
  /** Exchange IANA time zone for intraday labels (read on every format). */
  readonly timeZone: () => string;
  /** Each load reports whether the card shows demo data (`demo`), and whether the card labels it
   *  itself (`selfLabelled`: the explicit intraday demo history after the C2 interval rejection). The
   *  1-year history the DEMO adapter served in place of stored bars is labelled by DES (per region). */
  readonly onDemo: (demo: boolean, selfLabelled: boolean) => void;
  /** True for a buffer the DEMO adapter served (`DemoHub.isDemoBuffer`); absent means never demo. */
  readonly isDemoBuffer?: (buffer: ArrayBuffer) => boolean;
  readonly onBusy: (busy: boolean) => void;
  /** The last daily close of the 1-year history (the derived rows' fallback price); null when none. */
  readonly onLastClose: (last: LastClose | null) => void;
  /** SPEC-0006 A4.2 (X-06-A4-3): asks the host to sync daily bars once per mount after the first
   *  1-year render; `reload` means storage changed and the card re-reads it; an `error` with no bar
   *  drawn shows its plain sentence (host-sync `syncFailure`). Absent in demo mode. */
  readonly syncFromHost?: () => Promise<HostSyncResult>;
}

export interface PriceCard {
  readonly card: Card;
  /** Resolves when the first range has rendered (or failed with a statement). */
  readonly ready: Promise<void>;
  readonly range: PriceRange;
  /** The adjustment mode the card asks for (Raw after an adjustment rejection). */
  readonly mode: PriceAdjustmentMode;
  setRange(range: PriceRange): Promise<void>;
  setVisible(visible: boolean): void;
  /** PNG of the chart (Options -> Export PNG); null when no chart exists or the capture failed or was empty. */
  screenshot(): Promise<Blob | null>;
  destroy(): void;
}

type Candle = CandlestickData<Time> | WhitespaceData<Time>;
type Vol = HistogramData<Time> | WhitespaceData<Time>;

function emptyBars(): Bars {
  const f = (): Float64Array => new Float64Array(0);
  return { length: 0, time: f(), open: f(), high: f(), low: f(), close: f(), volume: f() };
}

/** Bars from index `from` to the end (views, no copy). */
export function sliceBars(bars: Bars, from: number): Bars {
  const a = Math.max(0, Math.min(bars.length, from));
  return {
    length: bars.length - a,
    time: bars.time.subarray(a),
    open: bars.open.subarray(a),
    high: bars.high.subarray(a),
    low: bars.low.subarray(a),
    close: bars.close.subarray(a),
    volume: bars.volume.subarray(a),
  };
}

/** The last session of intraday bars: everything within 20 h of the last bar's open. */
export function lastSession(bars: Bars): Bars {
  const i = lastPricedIndex(bars);
  if (i < 0) return emptyBars();
  const end = bars.time[i] ?? 0;
  let a = i;
  while (a > 0 && end - (bars.time[a - 1] ?? Number.NEGATIVE_INFINITY) < 20 * 3600) a--;
  return sliceBars(bars, a);
}

/** The last priced bar's close, time (ISO) and mode; null when no bar is priced. */
export function lastCloseOf(bars: Bars, mode: PriceAdjustmentMode): LastClose | null {
  const i = lastPricedIndex(bars);
  if (i < 0) return null;
  const close = bars.close[i];
  const t = bars.time[i];
  if (close === undefined || !Number.isFinite(close) || t === undefined || !Number.isFinite(t)) return null;
  return { close, timeUtc: new Date(t * 1000).toISOString(), mode };
}

const ns = (ms: number): bigint => BigInt(Math.floor(ms)) * 1_000_000n;

function zoneParts(t: number, tz: string): { hh: string; mm: string } {
  let hh = "";
  let mm = "";
  try {
    for (const p of new Intl.DateTimeFormat("en-GB", { timeZone: tz, hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(t * 1000)) {
      if (p.type === "hour") hh = p.value;
      else if (p.type === "minute") mm = p.value;
    }
  } catch {
    const d = new Date(t * 1000);
    hh = String(d.getUTCHours()).padStart(2, "0");
    mm = String(d.getUTCMinutes()).padStart(2, "0");
  }
  return { hh, mm };
}

export function createPriceCard(o: PriceCardOptions): PriceCard {
  const c = card("price", PRICE_TITLE);
  const parts: { destroy(): void }[] = [];
  let range: PriceRange = "1y";
  const seg = Segmented({ items: PRICE_RANGES.map((r) => ({ id: r.id, label: r.label })), activeId: range, size: "sm", onSelect: (id) => void load(id as PriceRange) });
  parts.push(seg);
  const demoSlot = h("span", "des-card__demo");
  c.head.append(seg.el, demoSlot, h("span", "des-card__sp"));
  const chips: Shortcut[] = PRICE_SHORTCUTS.map((code) => shortcutChip(o.ctx, code));
  for (const s of chips) c.head.append(s.el);

  const chartHost = h("div", "des-chart");
  const overlay = h("div", "des-chart__overlay");
  overlay.hidden = true;
  const themeNote = h("div", "des-chart__theme", THEME_UNAVAILABLE_TEXT);
  themeNote.hidden = true;
  const adjNote = h("div", "des-chart__adj");
  adjNote.hidden = true;
  c.body.classList.add("des-card__b--chart");
  const notes = h("div", "des-chart__notes");
  notes.append(themeNote, adjNote);
  c.body.append(chartHost, overlay, notes);
  chartHost.dataset["mode"] = PRICE_MODE;

  const warned = new Set<string>();
  let pal: ChartPalette = readChartPalette({ warned }).palette;
  let bars: Bars = emptyBars();
  let role: ColorRole = "neutral";
  let disposed = false;
  let seq = 0;
  let demoBadge: { destroy(): void } | null = null;
  let personalBadge: HTMLElement | null = null;
  let mode: PriceAdjustmentMode = PRICE_MODE;
  let adjStatement: { destroy(): void } | null = null;
  let synced = false;

  const intraday = (): boolean => range === "intraday";

  const chartOptions = (): DeepPartial<ChartOptions> => {
    const font = readChartFont();
    const layout: Record<string, unknown> = { attributionLogo: false };
    if (pal.bg !== null) layout["background"] = { type: ColorType.Solid, color: pal.bg };
    if (pal["text-muted"] !== null) layout["textColor"] = pal["text-muted"];
    if (font.fontFamily !== null) layout["fontFamily"] = font.fontFamily;
    if (font.fontSize !== null) layout["fontSize"] = font.fontSize;
    const line = pal.line === null ? {} : { color: pal.line };
    const border = pal.line === null ? {} : { borderColor: pal.line };
    const cross = pal["text-muted"] === null ? {} : { color: pal["text-muted"] };
    return {
      autoSize: true,
      layout,
      grid: { vertLines: { ...line }, horzLines: { ...line } },
      rightPriceScale: { ...border, scaleMargins: { top: 0.08, bottom: 0.04 } },
      timeScale: {
        lockVisibleTimeRangeOnResize: true,
        ...border,
        timeVisible: intraday(),
        secondsVisible: false,
        tickMarkFormatter: (time: Time, type: TickMarkType) => tickMark(time, type),
      },
      crosshair: { vertLine: { ...cross }, horzLine: { ...cross } },
      localization: { locale: "en-US", timeFormatter: (time: Time) => (typeof time === "number" ? formatBarDate(time, intraday() ? "1m" : "D", o.timeZone()) : "") },
    } as DeepPartial<ChartOptions>;
  };

  const tickMark = (time: Time, type: TickMarkType): string | null => {
    if (typeof time !== "number") return null;
    const d = new Date(time * 1000);
    switch (type) {
      case TickMarkType.Year:
        return String(d.getUTCFullYear());
      case TickMarkType.Month:
        return MONTHS[d.getUTCMonth()] ?? null;
      case TickMarkType.DayOfMonth:
        return String(d.getUTCDate());
      default: {
        const { hh, mm } = zoneParts(time, o.timeZone());
        return `${hh}:${mm}`;
      }
    }
  };

  const roleColor = (r: ColorRole): string | null => (r === "up" ? pal.up : r === "down" ? pal.down : pal["text-muted"]);

  const candleOptions = (): CandlestickSeriesPartialOptions => {
    const opts: Record<string, unknown> = {
      borderVisible: false,
      lastValueVisible: true,
      priceLineVisible: true,
      priceLineStyle: LineStyle.Dotted,
      priceLineWidth: 1,
    };
    if (pal.up !== null) {
      opts["upColor"] = pal.up;
      opts["wickUpColor"] = pal.up;
    }
    if (pal.down !== null) {
      opts["downColor"] = pal.down;
      opts["wickDownColor"] = pal.down;
    }
    const lastColor = roleColor(role);
    if (lastColor !== null) opts["priceLineColor"] = lastColor;
    return opts as CandlestickSeriesPartialOptions;
  };

  const volumeOptions = (): HistogramSeriesPartialOptions => {
    const opts: Record<string, unknown> = { priceFormat: { type: "volume" }, lastValueVisible: true, priceLineVisible: false };
    if (pal.line !== null) opts["color"] = pal.line;
    return opts as HistogramSeriesPartialOptions;
  };

  const volumeData = (): Vol[] =>
    toVolumeData(bars).map((it): Vol => {
      if (!("value" in it)) return { time: it.time as Time };
      const col = it.role === "up" ? pal["up-fill"] : it.role === "down" ? pal["down-fill"] : pal.line;
      return col === null ? { time: it.time as Time, value: it.value } : { time: it.time as Time, value: it.value, color: col };
    });

  const chart: IChartApi = createChart(chartHost, chartOptions());
  const candles: ISeriesApi<"Candlestick"> = chart.addSeries(CandlestickSeries, candleOptions(), 0);
  const volume: ISeriesApi<"Histogram"> = chart.addSeries(HistogramSeries, volumeOptions(), 1);
  chart.panes()[1]?.setStretchFactor(0.28);

  const repaint = (): void => {
    if (disposed) return;
    const read = readChartPalette({ warned });
    pal = read.palette;
    themeNote.hidden = !read.unavailable;
    chart.applyOptions(chartOptions());
    candles.applyOptions(candleOptions());
    volume.applyOptions(volumeOptions());
    volume.setData(volumeData());
  };
  themeNote.hidden = !readChartPalette({ warned }).unavailable;
  const watcher: ThemeWatcher = watchTheme(repaint);

  const showStatement = (lead: string, rest: string): void => {
    const st = Statement({ lead, rest, size: "sm" });
    overlay.replaceChildren(st.el);
    overlay.hidden = false;
  };

  // autoSize lays the chart out after the first ResizeObserver callback; a fit done at 0 px width is
  // dropped, so the card fits again once the plot has a width.
  let sized = false;
  const onSizeChange = (width: number): void => {
    if (sized || !(width > 0)) return;
    sized = true;
    if (bars.length > 0) chart.timeScale().fitContent();
  };
  chart.timeScale().subscribeSizeChange(onSizeChange);

  const render = (next: Bars): void => {
    bars = next;
    role = lastPriceRole(bars);
    candles.applyOptions(candleOptions());
    candles.setData(toOhlcData(bars) as Candle[]);
    volume.setData(volumeData());
    chart.applyOptions({ timeScale: { timeVisible: intraday() } });
    chart.timeScale().fitContent();
    if (bars.length === 0 || lastPricedIndex(bars) < 0) showStatement(NO_BARS_LEAD, "Try the other range.");
    else overlay.hidden = true;
  };

  const showDemo = (on: boolean): void => {
    if (on && demoBadge === null) {
      const b = DemoBadge();
      demoSlot.append(b.el);
      demoBadge = b;
    } else if (!on && demoBadge !== null) {
      demoBadge.destroy();
      demoBadge = null;
    }
  };

  /** The card's "Personal use" label while its bars come from a personal-use source. */
  const showPersonal = (on: boolean): void => {
    if (on && personalBadge === null) {
      personalBadge = h("span", "ui-demo-badge des-card__personal", PERSONAL_USE_LABEL);
      personalBadge.title = PERSONAL_USE_NOTE;
      demoSlot.append(personalBadge);
    } else if (!on && personalBadge !== null) {
      personalBadge.remove();
      personalBadge = null;
    }
  };

  const query = (interval: OhlcvInterval, startMs: number, endMs: number): OhlcvArrowQuery => ({
    kind: "ohlcv",
    figi: o.figi,
    startNs: ns(startMs),
    endNs: ns(endMs),
    mode,
    asOfUtc: new Date(endMs).toISOString(),
    interval,
  });

  /** Raw from now on for this mount, with G's inline note on the card. */
  const fallBackToRaw = (): void => {
    mode = "Raw";
    chartHost.dataset["mode"] = mode;
    if (adjStatement === null) {
      const st = Statement({ lead: ADJUSTMENT_UNAVAILABLE_LEAD, rest: ADJUSTMENT_UNAVAILABLE_REST, size: "sm" });
      adjStatement = st;
      adjNote.append(st.el);
    }
    adjNote.hidden = false;
  };

  /** One OHLCV request; an adjustment rejection is asked again for Raw bars over the same window. */
  async function ask(interval: OhlcvInterval, startMs: number, endMs: number): Promise<ArrayBuffer> {
    const first = query(interval, startMs, endMs);
    try {
      return await o.hub.queryArrowBatch(first);
    } catch (err) {
      if (!isAdjustmentRejection(err) || first.mode === "Raw") throw err;
      if (mode !== "Raw") {
        log.info("des price adjustment unavailable; showing raw prices", { mode: first.mode });
        fallBackToRaw();
      }
      return o.hub.queryArrowBatch(query(interval, startMs, endMs));
    }
  }

  /** `demo`: an explicit demo history (C2 rejection, labelled by the card); `served`: the DEMO
   *  adapter answered in place of the hub. */
  async function fetchRange(r: PriceRange): Promise<{ bars: Bars; demo: boolean; served: boolean; personal: boolean }> {
    const endMs = o.now();
    const served = (buf: ArrayBuffer): boolean => o.isDemoBuffer?.(buf) ?? false;
    const personal = (buf: ArrayBuffer): boolean => !served(buf) && isPersonalUseArrow(buf);
    if (r === "1y") {
      const buf = await ask("1d", endMs - 366 * DAY_MS, endMs);
      return { bars: decodeOhlcvArrow(buf), demo: false, served: served(buf), personal: personal(buf) };
    }
    try {
      const buf = await ask("1m", endMs - 7 * DAY_MS, endMs);
      return { bars: lastSession(decodeOhlcvArrow(buf)), demo: false, served: served(buf), personal: personal(buf) };
    } catch (err) {
      if (!isIntervalRejection(err)) throw err;
      // A3.5: the hub serves no intraday interval; show the explicit, labelled demo history.
      const buf = demoOhlcv(o.figi, "1m", { ...(o.symbol !== undefined ? { symbol: o.symbol } : {}), mode });
      return { bars: lastSession(decodeOhlcvArrow(buf)), demo: true, served: true, personal: false };
    }
  }

  async function load(r: PriceRange): Promise<void> {
    range = r;
    const my = ++seq;
    o.onBusy(true);
    try {
      const res = await fetchRange(r);
      if (disposed || my !== seq) return;
      showDemo(res.demo);
      showPersonal(res.personal);
      o.onDemo(res.demo || res.served, res.demo);
      render(res.bars);
      if (r === "1y") {
        const last = lastCloseOf(res.bars, mode);
        o.onLastClose(last !== null && res.personal ? { ...last, personalUse: true } : last);
      }
      if (r === "1y" && !res.demo && !synced && o.syncFromHost !== undefined) {
        synced = true;
        const sync = o.syncFromHost;
        void sync().then((res) => {
          if (disposed || range !== "1y") return;
          if (res.kind === "reload") void load("1y");
          else if (res.kind === "error" && lastPricedIndex(bars) < 0) showStatement(res.lead, res.rest);
        });
      }
    } catch {
      if (disposed || my !== seq) return;
      log.warn("des price history failed", { range: r });
      showDemo(false);
      showPersonal(false);
      o.onDemo(false, false);
      render(emptyBars());
      showStatement("Price history unavailable.", "The data source did not return bars for this range.");
    } finally {
      if (my === seq && !disposed) o.onBusy(false);
    }
  }

  const ready = load(range);

  return {
    card: c,
    ready,
    get range() {
      return range;
    },
    get mode() {
      return mode;
    },
    setRange(r) {
      seg.update({ activeId: r });
      return load(r);
    },
    setVisible(visible) {
      watcher.setVisible(visible);
    },
    screenshot() {
      if (disposed) return Promise.resolve(null);
      let canvas: HTMLCanvasElement;
      try {
        canvas = chart.takeScreenshot();
      } catch {
        return Promise.resolve(null);
      }
      return new Promise<Blob | null>((resolve) => {
        try {
          // An empty blob is a failed capture, never a 0-byte PNG.
          canvas.toBlob((b) => resolve(b !== null && b.size > 0 ? b : null), "image/png");
        } catch {
          resolve(null);
        }
      });
    },
    destroy() {
      disposed = true;
      seq++;
      watcher.dispose();
      chart.timeScale().unsubscribeSizeChange(onSizeChange);
      chart.remove();
      demoBadge?.destroy();
      adjStatement?.destroy();
      for (const s of chips) s.destroy();
      for (const p of parts.splice(0)) p.destroy();
      c.el.remove();
    },
  };
}
