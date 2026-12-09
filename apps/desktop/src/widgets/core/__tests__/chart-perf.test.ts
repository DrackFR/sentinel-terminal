// @vitest-environment jsdom
// Chart widget budgets (SPEC-0008 §5, §7 "G: loads a 100,000-bar Arrow fixture ..." and "Theme repaint
// of 12 charts holding 200 drawings each < 16.67 ms"). Lightweight Charts is the shared recorder, so
// the numbers cover the widget's own work (decode, conversion, option building, setData calls).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../chart/drawings/layer", async () => ({ createDrawingLayer: (await import("./helpers/chart-harness")).createStubLayer }));

import { CandlestickSeries, createChart } from "lightweight-charts";
import type { ISeriesApi, SeriesType } from "lightweight-charts";
import { decodeOhlcvArrow, encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { linkHub } from "../chart/link/hub";
import { THEME_CHANGE_EVENT, resolveColor } from "../chart/theme";
import { MAX_BARS, decodeAndSetData, mountChart } from "../chart/widget";
import type { ChartHandle } from "../chart/widget";
import { resetDemoUserState } from "../data/user-state";
import { clearRoot, fakeHub, makeCtx, setTokens, settle, stubLayers, stubRaf, weekdayBars } from "./helpers/chart-harness";
import type { RafQueue } from "./helpers/chart-harness";
import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";

function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)] ?? Number.NaN;
}

function report(line: string): void {
  (globalThis as { process?: { stdout?: { write(s: string): void } } }).process?.stdout?.write(`${line}\n`);
}

let raf: RafQueue;

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
  stubLayers.length = 0;
  raf = stubRaf();
});

afterEach(() => {
  vi.unstubAllGlobals();
  clearRoot();
});

describe("§5 100,000-bar OHLCV in G", () => {
  it("Arrow decode < 8.33 ms and decode + series conversion + setData < 50 ms (median)", { retry: 1 }, () => {
    const buffer = encodeOhlcvArrow(weekdayBars(MAX_BARS, Date.UTC(1700, 0, 1) / 1000));
    const el = document.createElement("div");
    const chart = createChart(el, {});
    const series = chart.addSeries(CandlestickSeries, {}) as ISeriesApi<SeriesType>;
    for (let i = 0; i < 3; i++) decodeAndSetData(buffer, series, "candles");
    const decode: number[] = [];
    const total: number[] = [];
    for (let i = 0; i < 9; i++) {
      let t0 = performance.now();
      decodeOhlcvArrow(buffer);
      decode.push(performance.now() - t0);
      t0 = performance.now();
      const bars = decodeAndSetData(buffer, series, "candles");
      total.push(performance.now() - t0);
      expect(bars.length).toBe(MAX_BARS);
    }
    const setData = lwc.calls.filter((c) => c.method === "setData");
    expect((setData[setData.length - 1]?.args[0] as unknown[]).length).toBe(MAX_BARS);
    report(`arrow_ipc_100k_ms decode median ${median(decode).toFixed(2)} ms; decode+convert+setData median ${median(total).toFixed(2)} ms`);
    expect(median(decode)).toBeLessThan(8.33);
    expect(median(total)).toBeLessThan(50);
  });
});

describe("§5 theme repaint of 12 charts holding 200 drawings each", () => {
  it("one theme change repaints all 12 charts in one frame < 16.67 ms (median)", { retry: 1 }, async () => {
    const bars = weekdayBars(2_000, Date.UTC(2018, 0, 1) / 1000);
    const handles: ChartHandle[] = [];
    const containers: HTMLElement[] = [];
    for (let i = 0; i < 12; i++) {
      const el = document.createElement("div");
      document.body.append(el);
      containers.push(el);
      const hub = fakeHub(() => encodeOhlcvArrow(bars));
      handles.push(mountChart(el, makeCtx(hub, { figi: "BCG000000019", symbol: "TEST", panelId: `p${i}`, group: i % 2 === 0 ? "A" : "B" })));
    }
    await settle(60);
    expect(stubLayers).toHaveLength(12);
    // Each stub layer re-resolves 200 drawings' token colours and requests a primitive redraw.
    let resolved = 0;
    for (const layer of stubLayers) {
      layer.onRepaint = () => {
        const pal = layer.host.getPalette();
        for (let k = 0; k < 200; k++) {
          const c = resolveColor(pal, k % 3 === 0 ? "accent" : `series-${(k % 8) + 1}`);
          if (c !== null) resolved++;
        }
      };
    }
    raf.flush();
    const times: number[] = [];
    for (let run = 0; run < 12; run++) {
      document.documentElement.style.setProperty("--up", run % 2 === 0 ? "#40c080" : "#4cc38a");
      document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
      expect(raf.pending()).toBe(12);
      const t0 = performance.now();
      raf.flush();
      times.push(performance.now() - t0);
    }
    const warm = times.slice(2);
    expect(resolved).toBe(12 * 12 * 200);
    report(`theme repaint 12 charts x 200 drawings: median ${median(warm).toFixed(2)} ms, max ${Math.max(...warm).toFixed(2)} ms`);
    expect(median(warm)).toBeLessThan(16.67);
    expect(lwc.colorsPassed().filter((c) => !CHART_COLOR_RE.test(c))).toEqual([]);
    for (const h of handles) h.unmount();
    for (const c of containers) c.remove();
    expect(lwc.liveCharts()).toHaveLength(0);
  });
});
