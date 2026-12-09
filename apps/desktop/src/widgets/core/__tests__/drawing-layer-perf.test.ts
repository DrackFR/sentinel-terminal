// @vitest-environment jsdom
// §5 drawing budgets for the layer's renderer and hit path: 200 drawings on one chart, pan/zoom redraw
// p95 < 8.33 ms (the primitive renderer's draw() against a stub 2D context, projection included) and
// hit-test < 1 ms (the primitive's hitTest, i.e. projection + model hit-test, as on every hover).
import { describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import type { IChartApi, ISeriesApi, ISeriesPrimitive, SeriesType, Time } from "lightweight-charts";
import * as LWC from "lightweight-charts";
import { allocBars } from "../chart/core/types";
import { createDrawingLayer } from "../chart/drawings/layer";
import { createDrawing, DRAWING_KINDS, pointArity } from "../chart/drawings/model";
import { DRAWINGS_NS, serializeDrawings } from "../chart/drawings/persist";
import type { RenderTarget } from "../chart/drawings/primitive";
import type { Drawing } from "../chart/drawings/types";
import { CHART_TOKENS, type ChartPalette } from "../chart/theme";
import { createMemoryUserState } from "../data/user-state";
import type { FakeChart, FakeSeries } from "./helpers/fake-lwc";

const FIGI = "FIGTEST00001";
const T0 = 1_767_225_600;
const DAY = 86_400;
const N_BARS = 500;

function palette(): ChartPalette {
  const out: Record<string, string> = {};
  CHART_TOKENS.forEach((t, i) => {
    out[t] = `#${(0x405060 + i * 0x030303).toString(16).padStart(6, "0")}`;
  });
  return out as ChartPalette;
}

function twoHundred(): Drawing[] {
  const out: Drawing[] = [];
  for (let i = 0; i < 200; i++) {
    const kind = DRAWING_KINDS[i % DRAWING_KINDS.length] ?? "trend";
    const n = kind === "path" ? 4 : pointArity(kind).min;
    const points = Array.from({ length: n }, (_, k) => ({
      t: T0 + ((i * 2 + k * 7) % N_BARS) * DAY,
      p: 150 + ((i * 13 + k * 29) % 200),
    }));
    out.push(
      createDrawing({
        id: `d${i}`,
        kind,
        points,
        style: { color: `series-${(i % 8) + 1}`, width: 1, dash: i % 3 === 0 ? "dash" : "solid" },
        ...(kind === "text" || kind === "price-note" ? { text: `Note ${i}` } : {}),
      }),
    );
  }
  return out;
}

function stubCtx(): CanvasRenderingContext2D {
  const noop = (): void => undefined;
  return {
    strokeStyle: "",
    fillStyle: "",
    lineWidth: 1,
    globalAlpha: 1,
    font: "",
    textAlign: "left",
    textBaseline: "alphabetic",
    lineCap: "butt",
    lineJoin: "miter",
    save: noop,
    restore: noop,
    setLineDash: noop,
    beginPath: noop,
    closePath: noop,
    moveTo: noop,
    lineTo: noop,
    rect: noop,
    ellipse: noop,
    arc: noop,
    stroke: noop,
    fill: noop,
    strokeRect: noop,
    fillRect: noop,
    fillText: noop,
    measureText: (s: string) => ({ width: s.length * 6 }),
  } as unknown as CanvasRenderingContext2D;
}

function percentile(samples: number[], q: number): number {
  const s = [...samples].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.ceil(q * s.length) - 1)] as number;
}

async function setup(): Promise<{ prim: ISeriesPrimitive<Time>; chart: FakeChart; count: number }> {
  const bars = allocBars(N_BARS);
  for (let i = 0; i < N_BARS; i++) {
    bars.time[i] = T0 + i * DAY;
    bars.open[i] = 200;
    bars.high[i] = 210;
    bars.low[i] = 190;
    bars.close[i] = 205;
  }
  const items = twoHundred();
  const json = serializeDrawings({ v: 1, figi: FIGI, scope: "D", mode: "SplitAdjusted", items }).json;
  const store = createMemoryUserState([[DRAWINGS_NS, `${FIGI}|D|SplitAdjusted`, json]]);
  const plotEl = document.createElement("div");
  const toolbarEl = document.createElement("div");
  document.body.append(toolbarEl, plotEl);
  plotEl.getBoundingClientRect = () => ({ left: 0, top: 0, right: 1200, bottom: 600, width: 1200, height: 600, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
  const chart = LWC.createChart(plotEl) as unknown as FakeChart;
  const series = chart.addSeries({ type: "Candlestick" }) as FakeSeries;
  const layer = createDrawingLayer({
    chart: chart as unknown as IChartApi,
    series: series as unknown as ISeriesApi<SeriesType>,
    plotEl,
    toolbarEl,
    getBars: () => bars,
    getInterval: () => "D",
    getPalette: palette,
    getSeriesKind: () => "ohlc",
    store,
    statement: () => undefined,
    onHistoryChange: () => undefined,
    zoomReset: () => undefined,
  });
  await layer.setContext({ figi: FIGI, scope: "D", mode: "SplitAdjusted" });
  return { prim: series.primitives[0] as ISeriesPrimitive<Time>, chart, count: layer.items().length };
}

describe("§5 drawing layer budgets (200 drawings)", () => {
  it("pan/zoom redraw p95 < 8.33 ms", { retry: 1 }, async () => {
    const { prim, chart, count } = await setup();
    expect(count).toBe(200);
    const renderer = prim.paneViews?.()[0]?.renderer();
    expect(renderer).toBeTruthy();
    const ctx = stubCtx();
    const mediaSize = { width: 1200, height: 600 };
    const target = {
      useMediaCoordinateSpace: <T>(f: (s: { context: CanvasRenderingContext2D; mediaSize: typeof mediaSize }) => T): T =>
        f({ context: ctx, mediaSize }),
    } as unknown as RenderTarget;
    const ts = chart.ts;
    const samples: number[] = [];
    // p95 is the mandated statistic here (§5): taken over 110 samples (>= 100) after 10 warm-up frames.
    for (let run = 0; run < 120; run++) {
      // Each frame pans and zooms: a new logical → pixel mapping.
      const scale = 2 + (run % 7) * 0.5;
      const offset = -run * 13;
      ts.logicalToCoordinate = (l: number) => (Number.isFinite(l) ? l * scale + offset : null);
      const t0 = performance.now();
      renderer?.draw(target);
      const dt = performance.now() - t0;
      if (run >= 10) samples.push(dt);
    }
    const p95 = percentile(samples, 0.95);
    const median = percentile(samples, 0.5);
    console.info(`[perf] drawing redraw, 200 drawings: median ${median.toFixed(3)} ms, p95 ${p95.toFixed(3)} ms\n`);
    expect(p95).toBeLessThan(8.33);
  });

  it("hit-test < 1 ms (projection + model hit-test, the hover path)", { retry: 1 }, async () => {
    const { prim } = await setup();
    const samples: number[] = [];
    for (let run = 0; run < 60; run++) {
      const x = 37 + run * 17;
      const y = 120 + (run * 7) % 300;
      const t0 = performance.now();
      prim.hitTest?.(x, y);
      const dt = performance.now() - t0;
      if (run >= 10) samples.push(dt);
    }
    const median = percentile(samples, 0.5);
    const p95 = percentile(samples, 0.95);
    console.info(`[perf] drawing hit-test, 200 drawings: median ${median.toFixed(3)} ms, p95 ${p95.toFixed(3)} ms\n`);
    expect(median).toBeLessThan(1);
  });
});
