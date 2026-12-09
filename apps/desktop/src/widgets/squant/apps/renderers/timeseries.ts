// `TimeSeries` renderer (SPEC-0016 §4.5) on the 2D chart engine. Arrow shape: `time` (date) +
// numeric columns. Options: `series: [{ column, label, type: "line" | "area" | "candle" |
// "histogram" | "band", pane?: 0|1|2, color?, dashed? / dash?, lower? (band), signed? (histogram),
// format? }]` (default: every numeric column as a line in pane 0), `candle: { open, high, low,
// close }`, `markers: { column }` (Utf8 "entry" / "exit" / ""), `guides: [{ value, label, pane?,
// tone?: "accent" | "muted" }]` (labelled dashed price lines), `format` (value format for every
// series without its own), `sync: "<group>"` (crosshair and visible range follow the other charts
// of the same app with the same group). Each pane carries a legend box (top-left) with the last
// values, which follow the crosshair; every line ends in a last-value tag on the price axis.
import {
  AreaSeries,
  CandlestickSeries,
  ColorType,
  CrosshairMode,
  HistogramSeries,
  type IChartApi,
  type ISeriesApi,
  LineSeries,
  LineStyle,
  type LogicalRange,
  type MouseEventParams,
  type SeriesMarker,
  type SeriesType,
  type Time,
  type UTCTimestamp,
  createChart,
  createSeriesMarkers,
} from "lightweight-charts";
import { Statement, readToken } from "../../../../ui";
import { type DecodedTable, decodeArrow, numbers, renderOptions, strings } from "../../shared/arrow";
import { Disposer, el } from "../../shared/dom";
import type { OutputRenderer } from "../contracts";
import { type Dash, type ValueFormat, dashOf, fadeIn, fmtOpt, fmtValue, obj, seriesToken, tokenAlpha } from "./canvas";
import { type SyncLink, joinSync } from "./sync";

type TsType = "line" | "area" | "candle" | "histogram" | "band";
interface TsSeries {
  readonly column: string;
  readonly label: string;
  readonly type: TsType;
  readonly pane: number;
  readonly token: `--${string}`;
  readonly dash: Dash;
  readonly lower: string | undefined;
  readonly signed: boolean;
  readonly format: ValueFormat | undefined;
}

function seriesSpecs(t: DecodedTable, o: Readonly<Record<string, unknown>>): TsSeries[] {
  const has = (c: unknown): c is string => typeof c === "string" && t.columns.some((x) => x.name === c && x.numeric);
  const out: TsSeries[] = [];
  const raw = Array.isArray(o["series"]) ? (o["series"] as unknown[]).map(obj) : [];
  const candle = obj(o["candle"]);
  const global = fmtOpt(o["format"]);
  if (raw.length === 0) {
    if (has(candle["close"])) raw.push({ column: candle["close"], type: "candle", label: "Price" });
    const used = new Set(Object.values(candle).filter((v): v is string => typeof v === "string"));
    for (const c of t.columns) if (c.numeric && !used.has(c.name)) raw.push({ column: c.name, label: c.name.replace(/_/g, " "), type: "line" });
  }
  let colorIdx = 0;
  for (const s of raw) {
    const type: TsType = s["type"] === "area" || s["type"] === "candle" || s["type"] === "histogram" || s["type"] === "band" ? s["type"] : "line";
    const column = typeof s["column"] === "string" ? s["column"] : typeof candle["close"] === "string" && type === "candle" ? candle["close"] : "";
    if (type !== "candle" && !has(column)) continue;
    if (type === "candle" && !(has(candle["open"]) && has(candle["high"]) && has(candle["low"]) && has(candle["close"]))) continue;
    const pane = typeof s["pane"] === "number" && s["pane"] >= 0 && s["pane"] <= 2 ? Math.floor(s["pane"]) : 0;
    const dash = s["dash"] === "dashed" || s["dash"] === "dotted" ? s["dash"] : undefined;
    out.push({
      column,
      label: typeof s["label"] === "string" ? s["label"] : column,
      type,
      pane,
      token: type === "candle" ? "--text" : seriesToken(colorIdx, s["color"]),
      dash: dashOf({ dashed: s["dashed"] === true, ...(dash !== undefined ? { dash } : {}) }),
      lower: has(s["lower"]) ? s["lower"] : undefined,
      signed: s["signed"] === true,
      format: fmtOpt(s["format"]) ?? global,
    });
    if (type !== "candle" && typeof s["color"] !== "string") colorIdx += 1;
  }
  return out.slice(0, 12);
}

function autoFormat(v: number, fmt: ValueFormat | undefined): string {
  if (fmt !== undefined) return fmtValue(v, fmt);
  return fmtValue(v, Math.abs(v) >= 1000 ? "num0" : "num2");
}

const lineStyle = (d: Dash): LineStyle => (d === "dashed" ? LineStyle.Dashed : d === "dotted" ? LineStyle.Dotted : LineStyle.Solid);

/** Canvas 2D availability (once): without it the engine cannot paint and a statement is shown. */
let canvasOk: boolean | undefined;
function canvasAvailable(): boolean {
  if (canvasOk === undefined) {
    try {
      canvasOk = document.createElement("canvas").getContext("2d") !== null;
    } catch {
      canvasOk = false;
    }
  }
  return canvasOk;
}

interface Built {
  chart: IChartApi;
  /** Re-places the per-pane legend boxes (after a resize). */
  layout(): void;
  dispose(): void;
}

interface LegendEntry {
  /** Value per bar time (epoch seconds), for synced crosshairs. */
  readonly at: ReadonlyMap<number, number>;
  readonly label: string;
  readonly token: `--${string}`;
  readonly dash: Dash;
  readonly block: boolean;
  readonly pane: number;
  readonly series: ISeriesApi<SeriesType>;
  readonly value: HTMLElement;
  readonly fmt: ValueFormat | undefined;
}

function legendBox(entries: readonly LegendEntry[]): HTMLElement {
  const box = el("div", "sq-chart__legend-box");
  for (const it of entries) {
    const row = el("div", "sq-chart__legend-row");
    const sw = el("span", `sq-chart__swatch sq-chart__swatch--${it.block ? "block" : "line"}${it.dash === "dashed" ? " is-dashed" : it.dash === "dotted" ? " is-dotted" : ""}`);
    sw.style.setProperty("--sq-swatch", `var(${it.token})`);
    row.append(sw, el("span", "sq-chart__legend-label", it.label), it.value);
    box.append(row);
  }
  return box;
}

function build(plot: HTMLElement, legendHost: HTMLElement, t: DecodedTable, o: Readonly<Record<string, unknown>>): Built {
  const specs = seriesSpecs(t, o);
  const times = numbers(t, "time").map((ms) => Math.round(ms / 1000) as UTCTimestamp);
  const chart = createChart(plot, {
    width: Math.max(1, plot.clientWidth),
    height: Math.max(1, plot.clientHeight),
    autoSize: false,
    layout: {
      background: { type: ColorType.Solid, color: readToken("--bg") },
      textColor: readToken("--text-faint"),
      fontSize: Number.parseFloat(readToken("--fs-micro")) || 10,
      fontFamily: readToken("--font-ui"),
      attributionLogo: false,
      panes: { separatorColor: readToken("--line"), separatorHoverColor: readToken("--line-strong"), enableResize: false },
    },
    grid: { vertLines: { color: readToken("--line-soft") }, horzLines: { color: readToken("--line-soft") } },
    rightPriceScale: { borderColor: readToken("--line"), scaleMargins: { top: 0.1, bottom: 0.06 } },
    timeScale: { borderColor: readToken("--line"), rightOffset: 2, fixLeftEdge: true, fixRightEdge: true },
    crosshair: {
      mode: CrosshairMode.Normal,
      vertLine: { color: readToken("--line-strong"), labelBackgroundColor: readToken("--surface-3"), style: LineStyle.Solid, width: 1 },
      horzLine: { color: readToken("--line-strong"), labelBackgroundColor: readToken("--surface-3"), style: LineStyle.Solid, width: 1 },
    },
    localization: { locale: "en-US" },
    handleScale: { axisPressedMouseMove: { time: true, price: false } },
  });
  const col = (name: string | undefined): number[] => (name === undefined ? [] : numbers(t, name));
  // Missing values stay on the time axis as whitespace, so charts of one app share their bars.
  const lineData = (vals: readonly number[]): ({ time: UTCTimestamp; value: number } | { time: UTCTimestamp })[] => {
    const out: ({ time: UTCTimestamp; value: number } | { time: UTCTimestamp })[] = [];
    times.forEach((time, i) => {
      const v = vals[i];
      out.push(v !== undefined && Number.isFinite(v) ? { time, value: v } : { time });
    });
    return out;
  };
  const entries: LegendEntry[] = [];
  const firstInPane = new Map<number, ISeriesApi<SeriesType>>();
  let primary: ISeriesApi<SeriesType> | undefined;
  let primaryValues: readonly number[] = [];
  // Requested panes are compacted in order (pane 0, then each lower pane actually used).
  const sorted = [...new Set(specs.map((s) => s.pane))].sort((a, b) => a - b);
  const paneIndex = (p: number): number => Math.max(0, sorted.indexOf(p));

  for (const s of specs) {
    const pi = paneIndex(s.pane);
    const fmt = s.format;
    const common = {
      priceLineVisible: false,
      lastValueVisible: s.type !== "band",
      priceFormat: { type: "custom" as const, formatter: (v: number) => autoFormat(v, fmt), minMove: 0.0001 },
    };
    const color = readToken(s.token);
    let api: ISeriesApi<SeriesType>;
    let values: readonly number[] = [];
    if (s.type === "candle") {
      const c = obj(o["candle"]);
      const op = col(c["open"] as string);
      const hi = col(c["high"] as string);
      const lo = col(c["low"] as string);
      const cl = col(c["close"] as string);
      const series = chart.addSeries(
        CandlestickSeries,
        { ...common, upColor: readToken("--up"), downColor: readToken("--down"), borderVisible: false, wickUpColor: readToken("--up"), wickDownColor: readToken("--down") },
        pi,
      );
      const data: { time: UTCTimestamp; open: number; high: number; low: number; close: number }[] = [];
      times.forEach((time, i) => {
        const v = [op[i], hi[i], lo[i], cl[i]];
        if (v.every((x) => x !== undefined && Number.isFinite(x))) data.push({ time, open: v[0] as number, high: v[1] as number, low: v[2] as number, close: v[3] as number });
      });
      series.setData(data);
      api = series;
      values = cl;
    } else if (s.type === "area") {
      values = col(s.column);
      const series = chart.addSeries(AreaSeries, { ...common, lineColor: color, lineWidth: 2, topColor: tokenAlpha(s.token, 0.22), bottomColor: tokenAlpha(s.token, 0), lineStyle: lineStyle(s.dash) }, pi);
      series.setData(lineData(values));
      api = series;
    } else if (s.type === "histogram") {
      values = col(s.column);
      const series = chart.addSeries(HistogramSeries, { ...common, color: tokenAlpha(s.token, 0.7) }, pi);
      const up = tokenAlpha("--up", 0.6);
      const down = tokenAlpha("--down", 0.6);
      series.setData(lineData(values).map((p) => (s.signed && "value" in p ? { ...p, color: p.value < 0 ? down : up } : p)));
      api = series;
    } else {
      values = col(s.column);
      const band = s.type === "band";
      // Band edges are dotted unless a pattern is given (they read as an envelope, not a series).
      const style = lineStyle(band && s.dash === "solid" ? "dotted" : s.dash);
      const series = chart.addSeries(
        LineSeries,
        { ...common, color: band ? tokenAlpha(s.token, 0.7) : color, lineWidth: band ? 1 : 2, lineStyle: style, crosshairMarkerVisible: !band, crosshairMarkerRadius: 3, crosshairMarkerBorderColor: readToken("--bg") },
        pi,
      );
      series.setData(lineData(values));
      api = series;
      if (band && s.lower !== undefined) {
        const lower = chart.addSeries(LineSeries, { ...common, color: tokenAlpha(s.token, 0.7), lineWidth: 1, lineStyle: style, crosshairMarkerVisible: false }, pi);
        lower.setData(lineData(col(s.lower)));
      }
    }
    if (!firstInPane.has(s.pane)) firstInPane.set(s.pane, api);
    if (primary === undefined && s.pane === 0) {
      primary = api;
      primaryValues = values;
    }
    const at = new Map<number, number>();
    times.forEach((tm, i) => {
      const v = values[i];
      if (v !== undefined && Number.isFinite(v)) at.set(tm, v);
    });
    entries.push({
      at,
      label: s.label,
      token: s.token,
      dash: s.type === "band" && s.dash === "solid" ? "dotted" : s.dash,
      block: s.type === "candle" || s.type === "histogram",
      pane: pi,
      series: api,
      value: el("span", "sq-chart__legend-value"),
      fmt,
    });
  }
  if (sorted.length > 1) {
    const ps = chart.panes();
    ps.forEach((p, i) => p.setStretchFactor(i === 0 ? 3 : 1));
  }
  // Entry / exit markers on the primary series.
  const markerCol = obj(o["markers"])["column"];
  if (primary !== undefined && typeof markerCol === "string" && t.columns.some((c) => c.name === markerCol)) {
    const kinds = strings(t, markerCol);
    const markers = kinds.flatMap((k, i): SeriesMarker<Time>[] => {
      const time = times[i];
      if (time === undefined) return [];
      if (k === "entry") return [{ time: time as Time, position: "belowBar" as const, shape: "arrowUp" as const, color: readToken("--up"), size: 0.8 }];
      if (k === "exit") return [{ time: time as Time, position: "aboveBar" as const, shape: "arrowDown" as const, color: readToken("--down"), size: 0.8 }];
      return [];
    });
    createSeriesMarkers(primary, markers);
  }
  // Horizontal guides (e.g. ±2σ on a z-score pane), labelled on the price axis.
  if (Array.isArray(o["guides"])) {
    for (const g of (o["guides"] as unknown[]).map(obj)) {
      if (typeof g["value"] !== "number") continue;
      const target = firstInPane.get(typeof g["pane"] === "number" ? g["pane"] : 0);
      const accent = g["tone"] === "accent";
      target?.createPriceLine({
        price: g["value"],
        color: readToken(accent ? "--accent-line" : "--text-faint"),
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title: typeof g["label"] === "string" ? g["label"] : "",
        axisLabelColor: readToken("--surface-3"),
        axisLabelTextColor: readToken(accent ? "--accent" : "--text-muted"),
      });
    }
  }
  chart.timeScale().fitContent();

  // Legend boxes, one per pane, with the last values (the crosshair values while hovering).
  legendHost.replaceChildren();
  const boxes: HTMLElement[] = [];
  for (let p = 0; p < sorted.length; p += 1) {
    const inPane = entries.filter((e) => e.pane === p);
    if (inPane.length === 0) continue;
    const box = legendBox(inPane);
    box.dataset["pane"] = String(p);
    boxes.push(box);
    legendHost.append(box);
  }
  const lastValues = (): void => {
    for (const it of entries) {
      const data = it.series.data();
      let v: number | undefined;
      for (let i = data.length - 1; i >= 0 && v === undefined; i -= 1) {
        const d = data[i] as { value?: number; close?: number };
        v = d.value ?? d.close;
      }
      it.value.textContent = v === undefined ? "" : autoFormat(v, it.fmt);
    }
  };
  const showAt = (p: MouseEventParams<Time>): void => {
    for (const it of entries) {
      const d = p.seriesData.get(it.series) as { value?: number; close?: number } | undefined;
      const v = d?.value ?? d?.close;
      it.value.textContent = v === undefined ? "" : autoFormat(v, it.fmt);
    }
  };
  const layout = (): void => {
    const panes = chart.panes();
    let top = 0;
    const tops: number[] = [];
    panes.forEach((pane) => {
      tops.push(top);
      top += pane.getHeight() + 1;
    });
    for (const box of boxes) box.style.setProperty("top", `${(tops[Number(box.dataset["pane"] ?? 0)] ?? 0) + 6}px`);
  };
  lastValues();
  layout();

  // Sync (crosshair + visible logical range) with the app's other charts in the same group.
  const valueAt = new Map<number, number>();
  times.forEach((tm, i) => {
    const v = primaryValues[i];
    if (v !== undefined && Number.isFinite(v)) valueAt.set(tm, v);
  });
  let ownActive = false;
  let remoteTime: number | undefined;
  let remoteRange: LogicalRange | undefined;
  const group = typeof o["sync"] === "string" ? o["sync"] : "";
  const link: SyncLink | undefined =
    group !== ""
      ? joinSync(plot, group, {
          crosshair(time) {
            if (time === undefined) {
              remoteTime = undefined;
              if (!ownActive) {
                chart.clearCrosshairPosition();
                lastValues();
              }
              return;
            }
            const v = valueAt.get(time);
            if (primary === undefined || v === undefined) {
              chart.clearCrosshairPosition();
              return;
            }
            remoteTime = time;
            ownActive = false;
            chart.setCrosshairPosition(v, time as UTCTimestamp, primary);
            for (const it of entries) {
              const x = it.at.get(time);
              it.value.textContent = x === undefined ? "" : autoFormat(x, it.fmt);
            }
          },
          range(from, to, bars) {
            if (bars !== times.length) return;
            remoteRange = { from, to } as LogicalRange;
            chart.timeScale().setVisibleLogicalRange(remoteRange);
          },
        })
      : undefined;
  const onMove = (p: MouseEventParams<Time>): void => {
    if (p.time === undefined) {
      lastValues();
      if (ownActive) {
        ownActive = false;
        link?.crosshair(undefined);
      }
      return;
    }
    showAt(p);
    const tm = p.time as number;
    if (remoteTime !== undefined && tm === remoteTime) return;
    ownActive = true;
    remoteTime = undefined;
    link?.crosshair(tm);
  };
  chart.subscribeCrosshairMove(onMove);
  const onRange = (r: LogicalRange | null): void => {
    if (r === null || link === undefined) return;
    if (remoteRange !== undefined && Math.abs(r.from - remoteRange.from) < 1e-6 && Math.abs(r.to - remoteRange.to) < 1e-6) return;
    remoteRange = undefined;
    link.range(r.from, r.to, times.length);
  };
  if (link !== undefined) chart.timeScale().subscribeVisibleLogicalRangeChange(onRange);
  return {
    chart,
    layout,
    dispose() {
      link?.leave();
      if (link !== undefined) chart.timeScale().unsubscribeVisibleLogicalRangeChange(onRange);
      chart.unsubscribeCrosshairMove(onMove);
      chart.remove();
      legendHost.replaceChildren();
    },
  };
}

export const TIMESERIES_RENDERER: OutputRenderer = {
  kind: "TimeSeries",
  render(container, arrow, options) {
    const d = new Disposer();
    const root = el("div", "sq-chart sq-chart--timeseries");
    const plot = el("div", "sq-chart__plot");
    const legendHost = el("div", "sq-chart__legend-host");
    root.append(plot, legendHost);
    container.append(root);
    let built: Built | undefined;
    let fallback: { readonly el: HTMLElement; destroy(): void } | undefined;
    let visible = true;
    let pending: ArrayBuffer | undefined;
    let cancelFade = (): void => undefined;
    d.add(() => cancelFade());

    const show = (buf: ArrayBuffer): void => {
      built?.dispose();
      built = undefined;
      fallback?.destroy();
      fallback = undefined;
      const t = decodeArrow(buf);
      const o = { ...options, ...renderOptions(t.metadata) };
      if (canvasAvailable()) {
        try {
          built = build(plot, legendHost, t, o);
          cancelFade();
          cancelFade = fadeIn(plot);
          return;
        } catch {
          built = undefined;
          plot.replaceChildren();
          legendHost.replaceChildren();
        }
      }
      fallback = Statement({ lead: "Chart unavailable", rest: `· ${t.rows.toLocaleString("en-US")} rows`, size: "sm" });
      plot.append(fallback.el);
    };

    const resize = (): void => {
      if (!visible || built === undefined) return;
      const w = plot.clientWidth;
      const h = plot.clientHeight;
      if (w > 0 && h > 0) {
        built.chart.resize(w, h);
        built.layout();
      }
    };
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(resize) : undefined;
    ro?.observe(plot);
    d.add(() => ro?.disconnect());
    show(arrow);

    return {
      update(buf) {
        if (!visible) {
          pending = buf;
          return;
        }
        show(buf);
      },
      setVisible(v) {
        if (v === visible) return;
        visible = v;
        root.hidden = !v;
        if (!v) {
          ro?.unobserve(plot);
          return;
        }
        ro?.observe(plot);
        if (pending !== undefined) {
          const p = pending;
          pending = undefined;
          show(p);
        }
        resize();
      },
      dispose() {
        d.dispose();
        built?.dispose();
        built = undefined;
        fallback?.destroy();
        fallback = undefined;
        root.remove();
      },
    };
  },
};
