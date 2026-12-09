// @vitest-environment jsdom
// PR #92 review round 2 (chart): F2 exchange zone from C1 ref.profile, G-LINK-1 settings-restored
// interval on mount, G-LINK-2 W/M receivers floor to the period holding a day, G-GIP-2 hidden GIP keeps
// every quote, focus ring, PNG capture failure, DEMO DATA strip.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../chart/drawings/layer", async () => ({ createDrawingLayer: (await import("./helpers/chart-harness")).createStubLayer }));

import type { ArrowQueryRequest, DatasetArrowQuery, UserStateStore } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import { encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { CSV_HEADER } from "../chart/core/csv";
import { resampleBars } from "../chart/core/resample";
import type { Bars } from "../chart/core/types";
import { allocBars } from "../chart/core/types";
import { linkHub } from "../chart/link/hub";
import type { LinkRange } from "../chart/link/logic";
import {
  DEMO_STRIP_CLASS,
  PNG_CAPTURE_FAILED,
  SETTINGS_NS,
  SNAPSHOT_COPIED_LEAD,
  SNAPSHOT_FAILED_LEAD,
  SNAPSHOT_NO_CLIPBOARD_LEAD,
  lastSessions,
  mountChart,
} from "../chart/widget";
import type { ChartHandle } from "../chart/widget";
import { encodeQuotes, encodeRows } from "../data/arrow";
import type { QuoteRow } from "../data/arrow";
import { DATASET_PROFILE, DATASET_SCHEMAS } from "../data/datasets";
import { demoSecurityBySymbol } from "../data/demo-securities";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import { DAY, clearRoot, fakeHost, fakeHub, makeCtx, setTokens, settle, stubLayers, stubRaf, weekdayBars } from "./helpers/chart-harness";
import type { FakeHub, RafQueue } from "./helpers/chart-harness";
import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";
import type { FakeChart, FakeSeries } from "./helpers/fake-lwc";

// Node's fs and URL are loaded dynamically (the project has no Node type declarations); the URL is
// Node's own class, since jsdom replaces the global one.
interface NodeFs {
  readFileSync(p: unknown, enc: string): string;
}
interface NodeUrl {
  URL: new (rel: string, base: string) => unknown;
}
const fsName = "node:fs";
const urlName = "node:url";
const nodeFs = (await import(/* @vite-ignore */ fsName)) as NodeFs;
const nodeUrl = (await import(/* @vite-ignore */ urlName)) as NodeUrl;
const readPack = (rel: string): string => nodeFs.readFileSync(new nodeUrl.URL(rel, import.meta.url), "utf8");

/** A FIGI outside the demo directory (a real security). */
const REAL_FIGI = "BCG000000019";
const PETR4 = demoSecurityBySymbol("PETR4");
if (PETR4 === undefined) throw new Error("demo directory lost PETR4");
const TICK_TIME = 3; // TickMarkType.Time

let raf: RafQueue;
let container: HTMLElement;
const handles: ChartHandle[] = [];
const extra: HTMLElement[] = [];

beforeEach(() => {
  clearRoot();
  setTokens();
  lwc.reset();
  linkHub.resetForTests();
  resetDemoUserState();
  stubLayers.length = 0;
  raf = stubRaf();
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  for (const e of extra.splice(0)) e.remove();
  expect(lwc.colorsPassed().filter((c) => !CHART_COLOR_RE.test(c))).toEqual([]);
  container.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  clearRoot();
});

// ---- helpers ---------------------------------------------------------------------------------------

/** n consecutive 1-minute bars from `startSec`. */
function minuteBars(n: number, startSec: number): Bars {
  const b = allocBars(n);
  for (let i = 0; i < n; i++) {
    b.time[i] = startSec + i * 60;
    b.open[i] = 10 + i * 0.01;
    b.high[i] = 10.5 + i * 0.01;
    b.low[i] = 9.5 + i * 0.01;
    b.close[i] = 10.1 + i * 0.01;
    b.volume[i] = 100;
  }
  return b;
}

function profileBuffer(figi: string, mic: string | null): ArrayBuffer {
  return encodeRows(DATASET_SCHEMAS[DATASET_PROFILE], [
    { figi, name: "Test Co", asset_class: "EQ", exchange_mic: mic, source: "test", known_at_utc: "2024-01-01T00:00:00Z" },
  ]);
}

interface ProfileHub extends FakeHub {
  readonly datasets: DatasetArrowQuery[];
}

/** A real hub: OHLCV from `bars`, ref.profile from `profile` (may be a pending promise). */
function profileHub(bars: (q: ArrowQueryRequest) => Bars, profile: () => ArrayBuffer | Promise<ArrayBuffer>): ProfileHub {
  const base = fakeHub((q) => encodeOhlcvArrow(bars(q)));
  const datasets: DatasetArrowQuery[] = [];
  return {
    ...base,
    datasets,
    queries: base.queries,
    topics: base.topics,
    unsubscribed: base.unsubscribed,
    async queryArrowBatch(req: ArrowQueryRequest) {
      if (req.kind === "dataset") {
        datasets.push(req);
        if (req.dataset === DATASET_PROFILE) return profile();
        return new ArrayBuffer(0);
      }
      return base.queryArrowBatch(req);
    },
  };
}

function deferred<T>(): { promise: Promise<T>; resolve: (v: T) => void } {
  let resolve: (v: T) => void = () => undefined;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

function mountIn(hub: FakeHub, o: Parameters<typeof makeCtx>[1] = {}, el: HTMLElement = container): ChartHandle {
  const h = mountChart(el, makeCtx(hub, { figi: REAL_FIGI, symbol: "PETR4", ...o }));
  handles.push(h);
  return h;
}

function newContainer(): HTMLElement {
  const el = document.createElement("div");
  document.body.append(el);
  extra.push(el);
  return el;
}

function lastChart(): FakeChart {
  const c = lwc.charts[lwc.charts.length - 1];
  if (c === undefined) throw new Error("no chart");
  return c;
}

function mainSeries(c: FakeChart): FakeSeries {
  const s = c.series.find((x) => !x.removed && x.paneIndex === 0 && ["Candlestick", "Bar", "Line", "Area", "Baseline"].includes(x.type) && x.priceLines.length > 0);
  if (s === undefined) throw new Error("no main series");
  return s;
}

type TickFormatter = (t: number, type: number) => string;
type TimeFormatter = (t: number) => string;

function tickFmt(c: FakeChart): TickFormatter {
  const f = (c.opts["timeScale"] as { tickMarkFormatter?: TickFormatter } | undefined)?.tickMarkFormatter;
  if (f === undefined) throw new Error("no tickMarkFormatter");
  return f;
}

function timeFmt(c: FakeChart): TimeFormatter {
  const f = (c.opts["localization"] as { timeFormatter?: TimeFormatter } | undefined)?.timeFormatter;
  if (f === undefined) throw new Error("no timeFormatter");
  return f;
}

function rangeCalls(c: FakeChart): { from: number; to: number }[] {
  return lwc.calls.filter((x) => x.target === `${c.id}.timeScale` && x.method === "setVisibleRange").map((x) => x.args[0] as { from: number; to: number });
}

function crosshairTimes(c: FakeChart): unknown[] {
  return lwc.calls.filter((x) => x.target === c.id && x.method === "setCrosshairPosition").map((x) => x.args[1]);
}

const utc = (y: number, m: number, d: number, h = 0, min = 0): number => Date.UTC(y, m, d, h, min) / 1000;

// ---- F2: exchange zone from C1 ref.profile -------------------------------------------------------

describe("F2 (D1): G/GIP take the exchange zone from the C1 ref.profile MIC", () => {
  // 20:00Z 03-05 → 01:59Z 03-06 = 17:00–22:59 in São Paulo (UTC−3): one BVMF session, two UTC days.
  const START = utc(2024, 2, 5, 20);
  const hist = minuteBars(360, START);

  it("GIP: a BVMF profile arriving after the history re-slices the session and re-localizes the axis, crosshair and legend", async () => {
    const prof = deferred<ArrayBuffer>();
    const hub = profileHub(() => hist, () => prof.promise);
    mountIn(hub, { code: "GIP" });
    await settle();
    const c = lastChart();
    // Before the profile: UTC (never a ticker-string lookup of "PETR4").
    expect(mainSeries(c).data).toHaveLength(lastSessions(hist, 1, "UTC").length);
    expect(mainSeries(c).data).toHaveLength(120);
    expect(tickFmt(c)(START, TICK_TIME)).toBe("20:00");
    expect(hub.datasets).toHaveLength(1);
    expect(hub.datasets[0]).toMatchObject({ kind: "dataset", dataset: DATASET_PROFILE, key: REAL_FIGI, params: {} });
    const appliesBefore = lwc.calls.filter((x) => x.target === c.id && x.method === "applyOptions").length;
    prof.resolve(profileBuffer(REAL_FIGI, "BVMF"));
    await settle();
    // Re-sliced in America/Sao_Paulo: the whole local session.
    expect(mainSeries(c).data).toHaveLength(360);
    expect(tickFmt(c)(START, TICK_TIME)).toBe("17:00");
    expect(timeFmt(c)(START)).toBe("Mar 05, 2024 17:00");
    const applied = lwc.calls.filter((x) => x.target === c.id && x.method === "applyOptions").slice(appliesBefore);
    expect(applied.some((x) => typeof (x.args[0] as { localization?: { timeFormatter?: unknown } }).localization?.timeFormatter === "function")).toBe(true);
    expect(applied.some((x) => typeof (x.args[0] as { timeScale?: { tickMarkFormatter?: unknown } }).timeScale?.tickMarkFormatter === "function")).toBe(true);
    // Legend of the last bar in the exchange zone.
    expect(container.querySelector(".chart-legend")?.textContent).toContain("Mar 05, 2024 22:59");
  });

  it("GIP5: an XLON profile localizes in Europe/London (BST in July), live bars kept across the re-slice", async () => {
    const t0 = utc(2024, 6, 1, 14, 30);
    const prof = deferred<ArrayBuffer>();
    const hub = profileHub(() => minuteBars(30, t0), () => prof.promise);
    mountIn(hub, { code: "GIP5" });
    await settle();
    const c = lastChart();
    // A live quote one minute after the history.
    hub.emit(`market:quote:${REAL_FIGI}`, encodeQuotes([quoteRow(REAL_FIGI, (t0 + 30 * 60 + 5) * 1000, 11, Number.NaN)]), { code: "A", sourceProvider: "test-feed", updatedAtUtc: "x" });
    raf.flush();
    expect(mainSeries(c).data).toHaveLength(31);
    expect(tickFmt(c)(t0, TICK_TIME)).toBe("14:30");
    prof.resolve(profileBuffer(REAL_FIGI, "XLON"));
    await settle();
    expect(tickFmt(c)(t0, TICK_TIME)).toBe("15:30");
    expect(timeFmt(c)(t0)).toBe("Jul 01, 2024 15:30");
    expect(mainSeries(c).data).toHaveLength(31);
  });

  it("a hidden chart re-runs the zone pipeline on setVisible(true), not while hidden", async () => {
    const prof = deferred<ArrayBuffer>();
    const hub = profileHub(() => hist, () => prof.promise);
    const h = mountIn(hub, { code: "GIP" });
    await settle();
    const c = lastChart();
    h.setVisible(false);
    const setDataBefore = lwc.calls.filter((x) => x.method === "setData").length;
    prof.resolve(profileBuffer(REAL_FIGI, "BVMF"));
    await settle();
    expect(lwc.calls.filter((x) => x.method === "setData").length).toBe(setDataBefore);
    h.setVisible(true);
    expect(mainSeries(c).data).toHaveLength(360);
  });

  it("demo mode (mock hub): the zone comes from the DEMO adapter's profile fixture (the same source as the demo bars); real data never uses a ticker", async () => {
    // Mock hub: every answer is empty → demo mode. PETR4's FIGI → BVMF, whatever the display symbol.
    const mock = fakeHub(() => new ArrayBuffer(0));
    mountIn(mock, { code: "GIP", figi: PETR4.figi, symbol: "ZZZZ" });
    await settle();
    const t = utc(2024, 2, 5, 20);
    expect(tickFmt(lastChart())(t, TICK_TIME)).toBe("17:00");
    // Demo mode, a placeholder FIGI shown as PETR4 (the shell's mock path): the DEMO adapter serves the
    // PETR4 profile fixture for it, as it serves PETR4's demo bars, so the axis follows BVMF. G itself holds
    // no ticker lookup (next test); the adapter's FIGI→symbol map is the demo's own.
    mountIn(fakeHub(() => new ArrayBuffer(0)), { code: "GIP", figi: REAL_FIGI, symbol: "PETR4" }, newContainer());
    await settle();
    expect(tickFmt(lastChart())(t, TICK_TIME)).toBe("17:00");
    // A real hub without a profile row: UTC as well.
    mountIn(profileHub(() => hist, () => new ArrayBuffer(0)), { code: "GIP", figi: REAL_FIGI, symbol: "PETR4" }, newContainer());
    await settle();
    expect(tickFmt(lastChart())(t, TICK_TIME)).toBe("20:00");
  });

  it("chart/widget.ts has no ticker-string lookup of the demo directory", () => {
    const src = readPack("../chart/widget.ts");
    expect(src).not.toMatch(/demoSecurityBySymbol|resolveDemoSecurity|BY_SYMBOL/);
    expect(src).toMatch(/demoSecurityByFigi\(figi\)/);
  });
});

// ---- G-LINK-1 / G-LINK-2 ---------------------------------------------------------------------------

function probe(group: string): { leave(): void; publishCrosshair(s: number | null): void; publishRange(r: LinkRange): void; ranges: LinkRange[] } {
  const ranges: LinkRange[] = [];
  const handle = linkHub.join({ getGroup: () => group, isEnabled: () => true, onCrosshair: () => undefined, onRange: (r) => ranges.push(r) });
  return { leave: () => handle.leave(), publishCrosshair: (s) => handle.publishCrosshair(s), publishRange: (r) => handle.publishRange(r), ranges };
}

/** D bars from 2023-06-01; W/M requests get the resampled bars (Monday / 1st of the month). */
const DAILY = weekdayBars(400, utc(2023, 5, 1));
function periodHub(): FakeHub {
  return fakeHub((q) => encodeOhlcvArrow(q.interval === "1w" ? resampleBars(DAILY, "W") : q.interval === "1mo" ? resampleBars(DAILY, "M") : DAILY));
}

function mountPeriod(group: string, interval: "D" | "W" | "M", panelId: string): FakeChart {
  const userState: UserStateStore = createMemoryUserState(interval === "D" ? [] : [[SETTINGS_NS, panelId, JSON.stringify({ interval })]]);
  mountIn(periodHub(), { figi: REAL_FIGI, symbol: "TEST", group, panelId, userState }, newContainer());
  return lastChart();
}

describe("G-LINK-1: a stored Default interval is part of the mount", () => {
  it("the chart applies the group's range and publishes nothing", async () => {
    const p = probe("A");
    const r = { from: utc(2024, 1, 5) + DAY / 2, to: utc(2024, 3, 15) + DAY / 2 };
    p.publishRange(r);
    const c = mountPeriod("A", "W", "panel-w");
    await settle();
    expect(p.ranges).toEqual([]);
    expect(linkHub.lastRange("A")).toEqual(r);
    const last = rangeCalls(c).at(-1);
    // The group range, snapped to the weeks holding its ends (Mon 02-05 … Mon 04-15).
    expect(last).toEqual({ from: utc(2024, 1, 5), to: utc(2024, 3, 15) });
    p.leave();
  });

  it("a user interval change after the mount still publishes", async () => {
    const c = mountPeriod("A", "W", "panel-w2");
    await settle();
    const p = probe("A");
    const el = c.container.closest(".chart-widget");
    (el?.querySelector('.chart-topbar [aria-label="Range"] button[data-id="1Y"]') as HTMLElement).click();
    expect(p.ranges).toHaveLength(1);
    p.leave();
  });
});

describe("G-LINK-2: W/M receivers resolve a day to the period holding it", () => {
  it("D crosshair on Thu 2024-03-07 and Fri 2024-03-08 → the week of Mon 2024-03-04; Thu 2024-03-21 → March on M", async () => {
    const d = mountPeriod("A", "D", "panel-d");
    const w = mountPeriod("A", "W", "panel-w");
    const m = mountPeriod("A", "M", "panel-m");
    await settle();
    d.emitCrosshair({ time: utc(2024, 2, 7), point: { x: 1, y: 1 } });
    expect(crosshairTimes(w).at(-1)).toBe(utc(2024, 2, 4));
    expect(crosshairTimes(m).at(-1)).toBe(utc(2024, 2, 1));
    d.emitCrosshair({ time: utc(2024, 2, 8), point: { x: 1, y: 1 } });
    expect(crosshairTimes(w).at(-1)).toBe(utc(2024, 2, 4));
    d.emitCrosshair({ time: utc(2024, 2, 21), point: { x: 1, y: 1 } });
    expect(crosshairTimes(m).at(-1)).toBe(utc(2024, 2, 1));
    expect(crosshairTimes(w).at(-1)).toBe(utc(2024, 2, 18));
  });

  it("an intraday sender's Friday 15:00Z lands on that week on W; D keeps the same day", async () => {
    const d = mountPeriod("A", "D", "panel-d");
    const w = mountPeriod("A", "W", "panel-w");
    await settle();
    const p = probe("A");
    p.publishCrosshair(utc(2024, 2, 8, 15));
    expect(crosshairTimes(w).at(-1)).toBe(utc(2024, 2, 4));
    expect(crosshairTimes(d).at(-1)).toBe(utc(2024, 2, 8));
    p.leave();
  });

  it("a D user range Fri 03-08 → Fri 03-22 is floored on W to Mon 03-04 → Mon 03-18", async () => {
    const d = mountPeriod("A", "D", "panel-d");
    const w = mountPeriod("A", "W", "panel-w");
    await settle();
    const before = rangeCalls(w).length;
    d.ts.emitUserRange({ from: utc(2024, 2, 8), to: utc(2024, 2, 22) });
    expect(rangeCalls(w).slice(before)).toEqual([{ from: utc(2024, 2, 4), to: utc(2024, 2, 18) }]);
  });
});

// ---- G-GIP-2: hidden GIP keeps every quote -------------------------------------------------------

function quoteRow(figi: string, tsMs: number, last: number, volume: number): QuoteRow {
  return { figi, tsNs: tsMs * 1e6, bid: last - 0.01, ask: last + 0.01, last, bidSize: 1, askSize: 1, volume };
}

describe("G-GIP-2: a hidden GIP folds quotes into the bars and defers only the paint", () => {
  it("5,000 rows over 100 minutes while hidden → every minute bar with its own volume delta after setVisible(true)", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const start = utc(2024, 2, 5, 14, 30);
    const hub = profileHub(() => minuteBars(60, start), () => new ArrayBuffer(0));
    const h = mountIn(hub, { code: "GIP" });
    await settle();
    const c = lastChart();
    expect(mainSeries(c).data).toHaveLength(60);
    h.setVisible(false);
    const q0 = start + 60 * 60; // the first minute after the history
    let cum = 1_000_000;
    for (let m = 0; m < 100; m++) {
      const rows: QuoteRow[] = [];
      for (let k = 0; k < 50; k++) {
        cum += 10;
        rows.push(quoteRow(REAL_FIGI, (q0 + m * 60 + k) * 1000, 20 + m * 0.01 + k * 0.001, cum));
      }
      hub.emit(`market:quote:${REAL_FIGI}`, encodeQuotes(rows), { code: "A", sourceProvider: "test-feed", updatedAtUtc: "x" });
    }
    expect(raf.pending()).toBe(0);
    h.setVisible(true);
    raf.flush();
    expect(mainSeries(c).data).toHaveLength(160);
    const csv = (await host.exportHandler?.("csv"))?.data as string;
    const lines = csv.trim().split("\n");
    expect(lines[0]).toBe(CSV_HEADER);
    const live = lines.slice(61).map((l) => l.split(","));
    expect(live).toHaveLength(100);
    live.forEach((cols, m) => {
      expect(cols[0]).toBe(new Date((q0 + m * 60) * 1000).toISOString().replace(".000Z", "Z"));
      // The first row has no previous cumulative volume: 49 deltas of 10; then 50 per minute.
      expect(Number(cols[5])).toBe(m === 0 ? 490 : 500);
    });
  });
});

// ---- focus ring, DEMO DATA strip (static CSS + DOM) ----------------------------------------------

const CSS = readPack("../chart/chart.css");

function ruleBody(selector: string): string | null {
  const esc = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const m = new RegExp(`(^|\\n|\\})\\s*${esc}\\s*\\{([^}]*)\\}`).exec(CSS);
  return m === null ? null : (m[2] ?? null);
}

describe("focus ring (a11y)", () => {
  it("chart.css shows a :focus-visible outline on the chart root and never removes it unconditionally", () => {
    const fv = ruleBody(".chart-widget:focus-visible");
    expect(fv).not.toBeNull();
    expect(fv).toMatch(/outline:\s*1px solid var\(--accent-line\)/);
    expect(ruleBody(".chart-widget") ?? "").not.toMatch(/outline:\s*(none|0)/);
  });
});

describe("DEMO DATA label strip", () => {
  it("with the Panel Host's demo label on, the chart root reserves a token-sized bottom strip", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    mountIn(fakeHub(() => new ArrayBuffer(0)), { figi: PETR4.figi, symbol: "PETR4" });
    await settle();
    expect(host.demo).toBe(true);
    const root = container.querySelector(".chart-widget");
    expect(root?.classList.contains(DEMO_STRIP_CLASS)).toBe(true);
    const body = ruleBody(`.chart-widget.${DEMO_STRIP_CLASS}`);
    expect(body).toMatch(/padding-bottom:\s*calc\(var\(--space-6\) \+ var\(--space-2\) \* 2\)/);
  });

  it("real data: no strip", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    mountIn(profileHub(() => weekdayBars(30, utc(2024, 0, 1)), () => new ArrayBuffer(0)));
    await settle();
    expect(host.demo).toBe(false);
    expect(container.querySelector(".chart-widget")?.classList.contains(DEMO_STRIP_CLASS)).toBe(false);
  });
});

// ---- PNG capture failure -------------------------------------------------------------------------

describe("PNG export / Snapshot never produce a 0-byte PNG", () => {
  function breakCapture(c: FakeChart, how: "empty" | "null" | "throw"): void {
    Object.defineProperty(c, "takeScreenshot", {
      configurable: true,
      value: () => {
        if (how === "throw") throw new Error("no canvas");
        const canvas = document.createElement("canvas");
        Object.defineProperty(canvas, "toBlob", {
          value: (cb: (b: Blob | null) => void) => cb(how === "null" ? null : new Blob([], { type: "image/png" })),
        });
        return canvas;
      },
    });
  }

  for (const how of ["empty", "null", "throw"] as const) {
    it(`capture ${how}: Export PNG rejects and the camera shows the failure, not a confirmation`, async () => {
      const host = fakeHost();
      registerPanelHost(container, host);
      class FakeClipboardItem {
        constructor(readonly items: Record<string, Blob>) {}
      }
      vi.stubGlobal("ClipboardItem", FakeClipboardItem);
      const written: unknown[] = [];
      Object.defineProperty(navigator, "clipboard", {
        value: { write: (items: unknown[]) => (written.push(items), Promise.resolve()) },
        configurable: true,
      });
      mountIn(profileHub(() => weekdayBars(30, utc(2024, 0, 1)), () => new ArrayBuffer(0)));
      await settle();
      breakCapture(lastChart(), how);
      await expect(host.exportHandler?.("png")).rejects.toThrow(PNG_CAPTURE_FAILED);
      const cam = [...container.querySelectorAll<HTMLButtonElement>(".chart-topbar button")].find((b) => b.getAttribute("aria-label") === "Snapshot PNG");
      cam?.click();
      await settle(10);
      const text = [...container.querySelectorAll(".chart-statements .ui-statement")].map((e) => e.textContent ?? "").join(" ");
      expect(text).toContain(SNAPSHOT_FAILED_LEAD);
      expect(text).not.toContain(SNAPSHOT_COPIED_LEAD);
      expect(text).not.toContain(SNAPSHOT_NO_CLIPBOARD_LEAD);
      expect(written).toHaveLength(0);
    });
  }
});
