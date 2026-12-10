// One Lightweight Charts surface for the batch J chart family (GV, GG, GR, HMS, SEAS paths, CIX, GN):
// lines and histograms on one time axis, optional stacked panes (GG), optional markers (GN). Colours come
// from the design tokens through the core chart theme reader; the on-chart logo stays off.
import {
  ColorType,
  HistogramSeries,
  LineSeries,
  createChart,
  createSeriesMarkers,
  type IChartApi,
  type ISeriesApi,
  type ISeriesMarkersPluginApi,
  type SeriesMarker,
  type Time,
  type UTCTimestamp,
} from "lightweight-charts";
import { h } from "../../ui/types";
import { readChartFont, readChartPalette, watchTheme, type ChartToken, type ThemeWatcher } from "../core/chart/theme";
import type { Point } from "./data";

export const SERIES_TOKENS: readonly ChartToken[] = ["series-1", "series-2", "series-3", "series-4", "series-5", "series-6", "series-7", "series-8"];

export interface SeriesSpec {
  readonly id: string;
  readonly title: string;
  readonly kind?: "line" | "histogram";
  /** Colour token (defaults to the next `series-n`). */
  readonly token?: ChartToken;
  readonly pane?: number;
  readonly width?: 1 | 2;
  /** Value format on the price scale. */
  readonly percent?: boolean;
}

export interface Marker {
  readonly time: number;
  readonly text: string;
}

export interface TimeChart {
  readonly el: HTMLElement;
  /** Replaces every series (and markers on the first one). */
  setSeries(series: readonly { spec: SeriesSpec; points: readonly Point[] }[], markers?: readonly Marker[]): void;
  destroy(): void;
}

export function createTimeChart(opts: { className?: string; timeVisible?: boolean; dayMonthOnly?: boolean } = {}): TimeChart {
  const el = h("div", `cj-chart ${opts.className ?? ""}`.trim());
  const host = h("div", "cj-chart__canvas");
  const legend = h("div", "cj-chart__legend");
  el.append(legend, host);
  const warned = new Set<string>();
  const palette = () => readChartPalette({ warned }).palette;

  const chartOptions = (): Record<string, unknown> => {
    const pal = palette();
    const font = readChartFont();
    const layout: Record<string, unknown> = { attributionLogo: false };
    if (pal.bg !== null) layout["background"] = { type: ColorType.Solid, color: pal.bg };
    if (pal["text-muted"] !== null) layout["textColor"] = pal["text-muted"];
    if (font.fontFamily !== null) layout["fontFamily"] = font.fontFamily;
    if (font.fontSize !== null) layout["fontSize"] = font.fontSize;
    const line = pal.line === null ? {} : { color: pal.line };
    const border = pal.line === null ? {} : { borderColor: pal.line };
    const localization: Record<string, unknown> = { locale: "en-US" };
    if (opts.dayMonthOnly === true) {
      localization["timeFormatter"] = (t: Time) => (typeof t === "number" ? new Date(t * 1000).toISOString().slice(5, 10) : String(t));
    }
    return {
      autoSize: true,
      layout,
      grid: { vertLines: { ...line }, horzLines: { ...line } },
      rightPriceScale: { ...border },
      timeScale: { ...border, timeVisible: opts.timeVisible === true },
      localization,
    };
  };

  const chart: IChartApi = createChart(host, chartOptions());
  let live: { spec: SeriesSpec; api: ISeriesApi<"Line"> | ISeriesApi<"Histogram">; points: readonly Point[] }[] = [];
  let markerApi: ISeriesMarkersPluginApi<Time> | null = null;

  const colorOf = (spec: SeriesSpec, i: number): string | undefined => {
    const pal = palette();
    const token = spec.token ?? SERIES_TOKENS[i % SERIES_TOKENS.length] ?? "accent";
    return pal[token] ?? pal.accent ?? undefined;
  };
  const seriesOptions = (spec: SeriesSpec, i: number): Record<string, unknown> => {
    const out: Record<string, unknown> = { priceLineVisible: false, lastValueVisible: true, title: "" };
    const c = colorOf(spec, i);
    if (c !== undefined) out["color"] = c;
    if (spec.kind !== "histogram") out["lineWidth"] = spec.width ?? 1;
    if (spec.percent === true) out["priceFormat"] = { type: "custom", formatter: (v: number) => `${v.toFixed(1)}%`, minMove: 0.01 };
    return out;
  };

  const showLegend = (time: number | null): void => {
    legend.replaceChildren(
      ...live.map((s, i) => {
        const p = time === null ? s.points[s.points.length - 1] : s.points.find((q) => q.time === time);
        const item = h("span", "cj-chart__key");
        const sw = h("i", "cj-chart__swatch");
        const c = colorOf(s.spec, i);
        if (c !== undefined) sw.style.background = c;
        const v = p === undefined ? "—" : s.spec.percent === true ? `${p.value.toFixed(2)}%` : fmtValue(p.value);
        item.append(sw, document.createTextNode(`${s.spec.title} ${v}`));
        return item;
      }),
    );
  };
  chart.subscribeCrosshairMove((param) => showLegend(typeof param.time === "number" ? param.time : null));

  let lastMarkers: readonly { time: number; text: string }[] = [];
  /** Event markers on the first series, in the accent token (re-applied when the theme changes). */
  const applyMarkers = (): void => {
    markerApi?.detach();
    markerApi = null;
    const first = live[0];
    if (lastMarkers.length === 0 || first === undefined) return;
    const color = colorOf({ id: "m", title: "", token: "accent" }, 0);
    if (color === undefined) return; // theme unreadable: markers wait for the next theme repaint
    const list: SeriesMarker<Time>[] = lastMarkers.map((m) => ({
      time: m.time as UTCTimestamp,
      position: "aboveBar",
      shape: "circle",
      text: m.text,
      color,
    }));
    markerApi = createSeriesMarkers(first.api as ISeriesApi<"Line">, list);
  };

  const watcher: ThemeWatcher = watchTheme(() => {
    applyMarkers();
    chart.applyOptions(chartOptions());
    live.forEach((s, i) => s.api.applyOptions(seriesOptions(s.spec, i)));
    showLegend(null);
  });

  return {
    el,
    setSeries(series, markers) {
      markerApi?.detach();
      markerApi = null;
      for (const s of live) chart.removeSeries(s.api);
      live = series.map(({ spec, points }, i) => {
        const def = spec.kind === "histogram" ? HistogramSeries : LineSeries;
        const api = chart.addSeries(def as typeof LineSeries, seriesOptions(spec, i) as never, spec.pane ?? 0);
        api.setData(points.map((p) => ({ time: p.time as UTCTimestamp, value: p.value })));
        return { spec, api, points };
      });
      lastMarkers = markers ?? [];
      applyMarkers();
      chart.timeScale().fitContent();
      showLegend(null);
      el.dataset["series"] = String(live.length);
      el.dataset["points"] = String(live.reduce((n, s) => n + s.points.length, 0));
    },
    destroy() {
      watcher.dispose();
      markerApi?.detach();
      chart.remove();
      el.remove();
    },
  };
}

function fmtValue(v: number): string {
  const a = Math.abs(v);
  if (a >= 1e9) return `${(v / 1e9).toFixed(2)}B`;
  if (a >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  if (a >= 1000) return v.toFixed(0);
  if (a >= 10) return v.toFixed(2);
  return v.toFixed(4);
}

/** A plain SVG histogram with an optional overlay curve (HRH: bins plus the fitted normal). */
export function histogramSvg(bins: readonly { lo: number; hi: number; count: number; normal: number }[], opts: { highlight?: number | null; label: (v: number) => string }): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const W = 640;
  const H = 240;
  const PAD = { l: 36, r: 8, t: 8, b: 22 };
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "cj-hist");
  svg.setAttribute("preserveAspectRatio", "none");
  if (bins.length === 0) return svg;
  const lo = bins[0]?.lo ?? 0;
  const hi = bins[bins.length - 1]?.hi ?? 1;
  const max = Math.max(1, ...bins.map((b) => Math.max(b.count, b.normal)));
  const x = (v: number): number => PAD.l + ((v - lo) / (hi - lo || 1)) * (W - PAD.l - PAD.r);
  const y = (v: number): number => H - PAD.b - (v / max) * (H - PAD.t - PAD.b);
  for (const b of bins) {
    const r = document.createElementNS(NS, "rect");
    r.setAttribute("x", String(x(b.lo) + 0.5));
    r.setAttribute("width", String(Math.max(0.5, x(b.hi) - x(b.lo) - 1)));
    r.setAttribute("y", String(y(b.count)));
    r.setAttribute("height", String(Math.max(0, y(0) - y(b.count))));
    r.setAttribute("class", b.hi <= 0 ? "cj-hist__bar is-down" : b.lo >= 0 ? "cj-hist__bar is-up" : "cj-hist__bar");
    const t = document.createElementNS(NS, "title");
    t.textContent = `${opts.label(b.lo)} to ${opts.label(b.hi)}: ${b.count}`;
    r.append(t);
    svg.append(r);
  }
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", bins.map((b, i) => `${i === 0 ? "M" : "L"}${x((b.lo + b.hi) / 2).toFixed(1)},${y(b.normal).toFixed(1)}`).join(" "));
  path.setAttribute("class", "cj-hist__normal");
  svg.append(path);
  if (opts.highlight !== undefined && opts.highlight !== null && opts.highlight >= lo && opts.highlight <= hi) {
    const l = document.createElementNS(NS, "line");
    l.setAttribute("x1", String(x(opts.highlight)));
    l.setAttribute("x2", String(x(opts.highlight)));
    l.setAttribute("y1", String(PAD.t));
    l.setAttribute("y2", String(H - PAD.b));
    l.setAttribute("class", "cj-hist__last");
    svg.append(l);
  }
  for (const v of [lo, (lo + hi) / 2, hi]) {
    const t = document.createElementNS(NS, "text");
    t.setAttribute("x", String(x(v)));
    t.setAttribute("y", String(H - 6));
    t.setAttribute("text-anchor", v === lo ? "start" : v === hi ? "end" : "middle");
    t.setAttribute("class", "cj-hist__axis");
    t.textContent = opts.label(v);
    svg.append(t);
  }
  const top = document.createElementNS(NS, "text");
  top.setAttribute("x", "2");
  top.setAttribute("y", String(PAD.t + 8));
  top.setAttribute("class", "cj-hist__axis");
  top.textContent = String(Math.round(max));
  svg.append(top);
  return svg;
}
