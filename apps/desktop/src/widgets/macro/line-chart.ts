// One Lightweight Charts line for the macro pack (brief §1: the `ECO` detail chart and the Focus
// trajectory). Colours come from the design tokens through the core chart theme reader; the
// on-chart logo stays off (the credit lives in the status bar, SPEC-0020 A7). A point legend shows
// the value, its observation date, `known_at` and vintage (D3 provenance).
import { ColorType, LineSeries, createChart, type IChartApi, type ISeriesApi, type MouseEventParams, type Time, type UTCTimestamp } from "lightweight-charts";
import { h } from "../../ui/types";
import { readChartFont, readChartPalette, watchTheme, type ThemeWatcher } from "../core/chart/theme";

export interface LinePoint {
  /** Observation date, epoch ms (UTC midnight). */
  readonly date: number;
  readonly value: number;
  /** Provenance shown in the point legend. */
  readonly knownAt: string;
  readonly vintageId: string;
}

export interface MacroLineChart {
  readonly el: HTMLElement;
  setData(points: readonly LinePoint[], format: (v: number) => string, dateText: (ms: number) => string): void;
  destroy(): void;
}

export function createMacroLineChart(): MacroLineChart {
  const el = h("div", "macro-chart");
  const host = h("div", "macro-chart__canvas");
  const legend = h("div", "macro-chart__legend");
  el.append(host, legend);
  const warned = new Set<string>();

  const options = (): Record<string, unknown> => {
    const pal = readChartPalette({ warned }).palette;
    const font = readChartFont();
    const layout: Record<string, unknown> = { attributionLogo: false };
    if (pal.bg !== null) layout["background"] = { type: ColorType.Solid, color: pal.bg };
    if (pal["text-muted"] !== null) layout["textColor"] = pal["text-muted"];
    if (font.fontFamily !== null) layout["fontFamily"] = font.fontFamily;
    if (font.fontSize !== null) layout["fontSize"] = font.fontSize;
    const line = pal.line === null ? {} : { color: pal.line };
    const border = pal.line === null ? {} : { borderColor: pal.line };
    return {
      autoSize: true,
      layout,
      grid: { vertLines: { ...line }, horzLines: { ...line } },
      rightPriceScale: { ...border },
      timeScale: { ...border, timeVisible: false },
      localization: { locale: "en-US" },
    };
  };
  const seriesOptions = (): Record<string, unknown> => {
    const pal = readChartPalette({ warned }).palette;
    const opts: Record<string, unknown> = { lineWidth: 1, priceLineVisible: false, lastValueVisible: true };
    if (pal.accent !== null) opts["color"] = pal.accent;
    return opts;
  };

  const chart: IChartApi = createChart(host, options());
  const series: ISeriesApi<"Line"> = chart.addSeries(LineSeries, seriesOptions());
  let points: readonly LinePoint[] = [];
  let byTime = new Map<number, LinePoint>();
  let fmt: (v: number) => string = String;
  let dateOf: (ms: number) => string = (ms) => new Date(ms).toISOString().slice(0, 10);

  const showLegend = (p: LinePoint | undefined): void => {
    legend.textContent = p === undefined ? "" : `${dateOf(p.date)} · ${fmt(p.value)} · known at ${p.knownAt} · ${p.vintageId}`;
  };
  const onMove = (param: MouseEventParams<Time>): void => {
    const t = typeof param.time === "number" ? param.time : undefined;
    showLegend(t === undefined ? points[points.length - 1] : byTime.get(t));
  };
  chart.subscribeCrosshairMove(onMove);

  const watcher: ThemeWatcher = watchTheme(() => {
    chart.applyOptions(options());
    series.applyOptions(seriesOptions());
  });

  return {
    el,
    setData(next, format, dateText) {
      points = next;
      fmt = format;
      dateOf = dateText;
      byTime = new Map(next.map((p) => [Math.floor(p.date / 1000), p]));
      series.setData(next.map((p) => ({ time: Math.floor(p.date / 1000) as UTCTimestamp, value: p.value })));
      chart.timeScale().fitContent();
      showLegend(next[next.length - 1]);
      el.dataset["points"] = String(next.length);
    },
    destroy() {
      watcher.dispose();
      chart.unsubscribeCrosshairMove(onMove);
      chart.remove();
      el.remove();
    },
  };
}
