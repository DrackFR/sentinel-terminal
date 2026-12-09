// Series and panes of the active indicators (SPEC-0008 §4.4 "Indicators", §4.4.4). Overlays go on the
// price pane, `own` indicators each get a pane below it. Values come from the pure registry over all
// loaded bars; NaN becomes a whitespace item, never 0. Every colour is a registry token name resolved
// through chart/theme.ts (§4.4.5).
import { HistogramSeries, LineSeries, LineStyle } from "lightweight-charts";
import type { IChartApi, IPriceLine, ISeriesApi, SeriesType, Time } from "lightweight-charts";
import { formatPrice, formatVolume } from "./core/legend";
import type { Bars, ChartInterval } from "./core/types";
import { scopeOf } from "./core/types";
import type { IndicatorDef, IndicatorId, IndicatorParams } from "./indicators/registry";
import { computeIndicator, getIndicator } from "./indicators/registry";
import { sessionKeys } from "./indicators/vwap";
import type { LegendIndicatorLine } from "./legend-view";
import type { ChartPalette } from "./theme";
import { resolveColor } from "./theme";

export interface ActiveIndicator {
  /** Instance key (the same indicator may be active twice with other parameters). */
  readonly uid: string;
  readonly id: IndicatorId;
  readonly params: IndicatorParams;
}

export interface IndicatorDataContext {
  readonly interval: ChartInterval;
  /** IANA zone of the exchange (VWAP sessions); "UTC" when unknown. */
  readonly timeZone: string;
  readonly palette: ChartPalette;
}

export interface IndicatorsView {
  /** Rebuilds every indicator series for this set. Returns inline statements (e.g. rejected params). */
  set(list: readonly ActiveIndicator[], bars: Bars, ctx: IndicatorDataContext): string[];
  /** Recomputes over all bars (data or forming-bar change). `fromIndex`: first bar that changed, for
   *  incremental series updates; omit for a full setData. */
  update(bars: Bars, ctx: IndicatorDataContext, fromIndex?: number): void;
  /** Re-resolves every token colour (theme change). */
  repaint(palette: ChartPalette): void;
  /** Legend lines for bar i (the hovered or last bar). */
  legendLines(i: number): LegendIndicatorLine[];
  /** Number of panes below the price pane. */
  ownPaneCount(): number;
  /** Series count (leak checks). */
  seriesCount(): number;
  dispose(): void;
}

type AnySeries = ISeriesApi<SeriesType>;

interface ValueItem {
  time: Time;
  value?: number;
  color?: string;
}

interface OutputSeries {
  readonly key: string;
  readonly token: string;
  readonly style: "line" | "histogram";
  readonly dashed: boolean;
  readonly series: AnySeries;
}

interface Drawn {
  readonly active: ActiveIndicator;
  readonly def: IndicatorDef;
  readonly pane: number;
  readonly outputs: OutputSeries[];
  readonly levels: { readonly line: IPriceLine; readonly price: number }[];
  values: Readonly<Record<string, Float64Array>>;
  /** Volume only: cached mutable items so a theme change recolours without reallocating. */
  volumeItems: ValueItem[] | null;
}

function shortLabel(def: IndicatorDef, params: IndicatorParams): string {
  const head = def.id === "Volume" ? "Vol" : def.id;
  const nums = def.params.map((p) => {
    const v = params[p.key] ?? p.def;
    return String(v);
  });
  return [head, ...nums].join(" ");
}

function lineOptions(token: string, dashed: boolean, palette: ChartPalette): Record<string, unknown> {
  const color = resolveColor(palette, token);
  return {
    ...(color !== null ? { color } : {}),
    lineWidth: 1,
    lineStyle: dashed ? LineStyle.Dashed : LineStyle.Solid,
    priceLineVisible: false,
    lastValueVisible: true,
    crosshairMarkerVisible: false,
  };
}

function histogramOptions(token: string, palette: ChartPalette, volume: boolean): Record<string, unknown> {
  const color = resolveColor(palette, token);
  return {
    ...(color !== null ? { color } : {}),
    priceLineVisible: false,
    lastValueVisible: true,
    ...(volume ? { priceFormat: { type: "volume" } } : {}),
  };
}

function levelOptions(price: number, palette: ChartPalette): Record<string, unknown> {
  const color = resolveColor(palette, "text-muted");
  return {
    price,
    ...(color !== null ? { color } : {}),
    lineWidth: 1,
    lineStyle: LineStyle.Dashed,
    axisLabelVisible: false,
    title: "",
  };
}

function volumeToken(def: IndicatorDef, role: number): string {
  const c = def.barColors;
  if (c === undefined) return "line";
  return role > 0 ? c.up : role < 0 ? c.down : c.neutral;
}

export function createIndicatorsView(chart: IChartApi): IndicatorsView {
  let drawn: Drawn[] = [];
  let palette: ChartPalette | null = null;
  let barsRef: Bars | null = null;
  let sessionCache: { times: Float64Array; zone: string; keys: Float64Array } | null = null;

  const sessionKeyFor = (bars: Bars, zone: string): Float64Array => {
    if (sessionCache !== null && sessionCache.times === bars.time && sessionCache.zone === zone) return sessionCache.keys;
    let keys: Float64Array;
    try {
      keys = sessionKeys(bars.time, zone);
    } catch {
      keys = sessionKeys(bars.time, "UTC");
    }
    sessionCache = { times: bars.time, zone, keys };
    return keys;
  };

  const compute = (d: Drawn, bars: Bars, ctx: IndicatorDataContext): void => {
    const extra = d.def.id === "VWAP" ? { sessionKey: sessionKeyFor(bars, ctx.timeZone) } : {};
    d.values = computeIndicator(d.active.id, d.active.params, bars, extra);
  };

  const items = (bars: Bars, out: Float64Array | undefined, from: number): ValueItem[] => {
    const res: ValueItem[] = [];
    const n = bars.length;
    for (let i = from; i < n; i++) {
      const t = bars.time[i] ?? Number.NaN;
      if (!Number.isFinite(t)) continue;
      const v = out?.[i] ?? Number.NaN;
      res.push(Number.isFinite(v) ? { time: t as Time, value: v } : { time: t as Time });
    }
    return res;
  };

  const volumeItems = (d: Drawn, bars: Bars, from: number): ValueItem[] => {
    const vol = d.values["volume"];
    const role = d.values["role"];
    const res: ValueItem[] = [];
    for (let i = from; i < bars.length; i++) {
      const t = bars.time[i] ?? Number.NaN;
      if (!Number.isFinite(t)) continue;
      const v = vol?.[i] ?? Number.NaN;
      if (!Number.isFinite(v)) {
        res.push({ time: t as Time });
        continue;
      }
      const color = palette === null ? null : resolveColor(palette, volumeToken(d.def, role?.[i] ?? 0));
      res.push(color !== null ? { time: t as Time, value: v, color } : { time: t as Time, value: v });
    }
    return res;
  };

  const pushData = (d: Drawn, bars: Bars, from: number | undefined): void => {
    for (const o of d.outputs) {
      if (d.def.id === "Volume") {
        if (from === undefined || d.volumeItems === null) {
          d.volumeItems = volumeItems(d, bars, 0);
          o.series.setData(d.volumeItems as never);
        } else {
          const tail = volumeItems(d, bars, from);
          for (const it of tail) o.series.update(it as never);
          d.volumeItems = null;
        }
        continue;
      }
      const out = d.values[o.key];
      if (from === undefined) o.series.setData(items(bars, out, 0) as never);
      else for (const it of items(bars, out, from)) o.series.update(it as never);
    }
  };

  const removeAll = (): void => {
    for (const d of drawn) {
      for (const o of d.outputs) {
        try {
          chart.removeSeries(o.series);
        } catch {
          // The chart may already be gone (unmount order); nothing else to release.
        }
      }
    }
    drawn = [];
  };

  return {
    set(list, bars, ctx) {
      removeAll();
      palette = ctx.palette;
      barsRef = bars;
      const statements: string[] = [];
      let ownPane = 0;
      const pal = ctx.palette;
      for (const active of list) {
        const def = getIndicator(active.id);
        if (def === undefined) continue;
        if (def.intradayOnly === true && scopeOf(ctx.interval) === "D") continue;
        const probe: Drawn = { active, def, pane: 0, outputs: [], levels: [], values: {}, volumeItems: null };
        try {
          compute(probe, bars, ctx);
        } catch (err) {
          statements.push(err instanceof RangeError ? err.message : `${def.label} could not be computed.`);
          continue;
        }
        const pane = def.pane === "price" ? 0 : ++ownPane;
        const d: Drawn = { ...probe, pane, outputs: [], levels: [] };
        for (const out of def.outputs) {
          const series =
            out.style === "histogram"
              ? chart.addSeries(HistogramSeries, histogramOptions(out.color, pal, def.id === "Volume") as never, pane)
              : chart.addSeries(LineSeries, lineOptions(out.color, out.dashed === true, pal) as never, pane);
          d.outputs.push({ key: out.key, token: out.color, style: out.style, dashed: out.dashed === true, series: series as AnySeries });
        }
        const first = d.outputs[0];
        if (def.levels !== undefined && first !== undefined) {
          for (const price of def.levels) d.levels.push({ price, line: first.series.createPriceLine(levelOptions(price, pal) as never) });
        }
        pushData(d, bars, undefined);
        drawn.push(d);
      }
      const panes = chart.panes();
      if (ownPane > 0) {
        panes[0]?.setStretchFactor(ownPane <= 1 ? 4 : 1.5 * ownPane);
        for (let k = 1; k <= ownPane; k++) panes[k]?.setStretchFactor(1);
      }
      return statements;
    },

    update(bars, ctx, fromIndex) {
      palette = ctx.palette;
      barsRef = bars;
      for (const d of drawn) {
        try {
          compute(d, bars, ctx);
        } catch {
          continue;
        }
        pushData(d, bars, fromIndex === undefined ? undefined : Math.max(0, Math.min(fromIndex, bars.length)));
      }
    },

    repaint(next) {
      palette = next;
      for (const d of drawn) {
        for (const o of d.outputs) {
          o.series.applyOptions(
            (o.style === "histogram" ? histogramOptions(o.token, next, d.def.id === "Volume") : lineOptions(o.token, o.dashed, next)) as never,
          );
        }
        for (const lv of d.levels) lv.line.applyOptions(levelOptions(lv.price, next) as never);
        if (d.def.id === "Volume" && barsRef !== null) {
          const vol = d.outputs[0];
          if (vol === undefined) continue;
          const roleArr = d.values["role"];
          if (d.volumeItems === null) {
            d.volumeItems = volumeItems(d, barsRef, 0);
          } else {
            const colors = [-1, 0, 1].map((r) => resolveColor(next, volumeToken(d.def, r)));
            let k = 0;
            for (let i = 0; i < barsRef.length; i++) {
              if (!Number.isFinite(barsRef.time[i] ?? Number.NaN)) continue;
              const it = d.volumeItems[k++];
              if (it === undefined || it.value === undefined) continue;
              const r = roleArr?.[i] ?? 0;
              const c = colors[r > 0 ? 2 : r < 0 ? 0 : 1] ?? null;
              if (c !== null) it.color = c;
              else delete it.color;
            }
          }
          vol.series.setData(d.volumeItems as never);
        }
      }
    },

    legendLines(i) {
      const lines: LegendIndicatorLine[] = [];
      for (const d of drawn) {
        const values = d.def.outputs.map((out) => {
          const v = d.values[out.key]?.[i];
          if (d.def.id === "Volume") {
            const role = d.values["role"]?.[i] ?? 0;
            return { text: formatVolume(v), token: role > 0 ? "up" : role < 0 ? "down" : "text-muted" };
          }
          return { text: formatPrice(v), token: out.color };
        });
        lines.push({ key: d.active.uid, label: shortLabel(d.def, d.active.params), values });
      }
      return lines;
    },

    ownPaneCount() {
      return drawn.reduce((m, d) => Math.max(m, d.pane), 0);
    },

    seriesCount() {
      return drawn.reduce((n, d) => n + d.outputs.length, 0);
    },

    dispose() {
      removeAll();
      barsRef = null;
      sessionCache = null;
    },
  };
}
