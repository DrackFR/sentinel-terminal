// Shared harness for the chart widget tests (chart-*.test.ts): token setup, a manual rAF queue, a
// scriptable fake DataHub, a mount context, a stub drawing layer and a fake Panel Host. Test-only.
import type { ISeriesApi, SeriesType } from "lightweight-charts";
import { vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, OhlcvArrowQuery, UserStateStore, WidgetMountContext } from "../../../../registry/contracts";
import type { ExportFormat, ExportResult, PanelHelp, PanelHost } from "../../../../ui";
import type { Bars } from "../../chart/core/types";
import { allocBars } from "../../chart/core/types";
import type { DrawingLayer, DrawingLayerHost } from "../../chart/drawings/layer-types";
import { CHART_TOKENS } from "../../chart/theme";
import type { ChartToken } from "../../chart/theme";
import type { FreshnessMeta } from "../../data/types";

// Test-only token values (tests may contain colour literals).
export const TOKENS: Record<ChartToken, string> = {
  bg: "#000000",
  surface: "#0a0a0b",
  line: "rgba(255, 255, 255, 0.12)",
  text: "#ededee",
  "text-muted": "rgba(237, 237, 238, 0.62)",
  accent: "#78aaff",
  up: "#4cc38a",
  down: "#e5484d",
  "up-fill": "rgba(76, 195, 138, 0.16)",
  "down-fill": "rgba(229, 72, 77, 0.16)",
  "series-1": "#78aaff",
  "series-2": "#ededee",
  "series-3": "#e3c07b",
  "series-4": "#7fd1b9",
  "series-5": "#e58fa0",
  "series-6": "#b59cff",
  "series-7": "#f0a36b",
  "series-8": "#93a7bb",
};

export function setTokens(overrides: Partial<Record<ChartToken, string>> = {}): void {
  const root = document.documentElement;
  for (const t of CHART_TOKENS) root.style.setProperty(`--${t}`, overrides[t] ?? TOKENS[t]);
  root.style.setProperty("--font-ui", "Inter, sans-serif");
  root.style.setProperty("--fs-micro", "10px");
}

export function clearRoot(): void {
  const root = document.documentElement;
  root.removeAttribute("style");
  root.removeAttribute("class");
  root.removeAttribute("data-theme");
}

// ---- rAF ----------------------------------------------------------------------------------------

export interface RafQueue {
  readonly pending: () => number;
  /** Runs the frames queued so far (not the ones they queue). Returns how many ran. */
  flush(): number;
  readonly requested: () => number;
}

export function stubRaf(): RafQueue {
  let frames: { id: number; cb: FrameRequestCallback }[] = [];
  let next = 1;
  let requested = 0;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback): number => {
    const id = next++;
    requested++;
    frames.push({ id, cb });
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number): void => {
    frames = frames.filter((f) => f.id !== id);
  });
  return {
    pending: () => frames.length,
    requested: () => requested,
    flush() {
      const run = frames;
      frames = [];
      for (const f of run) f.cb(performance.now());
      return run.length;
    },
  };
}

export async function settle(rounds = 30): Promise<void> {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    if (i % 10 === 9) await new Promise<void>((r) => setTimeout(r, 0));
  }
}

// ---- bars -----------------------------------------------------------------------------------------

export const DAY = 86_400;

/** n weekday daily bars from `startSec` (00:00Z), close = 100 + i, open = close - 1. */
export function weekdayBars(n: number, startSec: number): Bars {
  const b = allocBars(n);
  let t = startSec;
  for (let i = 0; i < n; i++) {
    while ([0, 6].includes(new Date(t * 1000).getUTCDay())) t += DAY;
    const c = 100 + i;
    b.time[i] = t;
    b.open[i] = c - 1;
    b.high[i] = c + 2;
    b.low[i] = c - 3;
    b.close[i] = c;
    b.volume[i] = 1000 + i;
    t += DAY;
  }
  return b;
}

// ---- fake DataHub -------------------------------------------------------------------------------

export interface FakeHub extends DataHubClient {
  readonly queries: OhlcvArrowQuery[];
  readonly topics: string[];
  readonly unsubscribed: string[];
  /** Pushes a frame to every subscriber of the topic. */
  emit(topic: string, buffer: ArrayBuffer, meta: FreshnessMeta): void;
  subscriberCount(): number;
}

export type OhlcvResponder = (q: OhlcvArrowQuery) => ArrayBuffer | Promise<ArrayBuffer>;

export function fakeHub(onOhlcv: OhlcvResponder, opts: { quoteReject?: unknown } = {}): FakeHub {
  const queries: OhlcvArrowQuery[] = [];
  const topics: string[] = [];
  const unsubscribed: string[] = [];
  const subs = new Map<string, Set<(b: ArrayBuffer, m: FreshnessMeta) => void>>();
  return {
    queries,
    topics,
    unsubscribed,
    emit(topic, buffer, meta) {
      for (const cb of [...(subs.get(topic) ?? [])]) cb(buffer, meta);
    },
    subscriberCount() {
      let n = 0;
      for (const s of subs.values()) n += s.size;
      return n;
    },
    async subscribeTopic(topic, cb) {
      if (opts.quoteReject !== undefined) throw opts.quoteReject;
      topics.push(topic);
      let set = subs.get(topic);
      if (set === undefined) {
        set = new Set();
        subs.set(topic, set);
      }
      set.add(cb);
      return async () => {
        unsubscribed.push(topic);
        set?.delete(cb);
      };
    },
    async queryArrowBatch(req: ArrowQueryRequest) {
      if (req.kind !== "ohlcv") return new ArrayBuffer(0);
      queries.push(req);
      return onOhlcv(req);
    },
    executeControlCommand<T>(): Promise<T> {
      return Promise.reject(new Error("not supported"));
    },
  };
}

// ---- context, host, layer ------------------------------------------------------------------------

export interface CtxOptions {
  readonly code?: string;
  readonly figi?: string;
  readonly symbol?: string;
  readonly group?: string;
  readonly panelId?: string;
  readonly userState?: UserStateStore;
  readonly requestMaximize?: () => void;
}

export function makeCtx(hub: DataHubClient, o: CtxOptions = {}): WidgetMountContext & { freshness: FreshnessMeta[] } {
  const freshness: FreshnessMeta[] = [];
  const code = o.code ?? "G";
  return {
    panelId: o.panelId ?? "panel-1",
    commandCode: code === "GIP5" ? "GIP" : code,
    invokedCode: code,
    ...(o.figi !== undefined ? { canonicalFigi: o.figi } : {}),
    ...(o.symbol !== undefined ? { symbolDisplay: o.symbol } : {}),
    tickerGroup: o.group ?? "None",
    dataHub: hub,
    onFreshnessChange: (m) => freshness.push(m),
    onNavigateSymbol: () => undefined,
    ...(o.userState !== undefined ? { userState: o.userState } : {}),
    ...(o.requestMaximize !== undefined ? { requestMaximize: o.requestMaximize } : {}),
    freshness,
  };
}

export interface FakeHost extends PanelHost {
  readonly calls: { method: string; args: unknown[] }[];
  exportHandler: ((f: ExportFormat) => Promise<ExportResult>) | undefined;
  settings: ((el: HTMLElement) => () => void) | undefined;
  help: PanelHelp | undefined;
  demo: boolean;
  suffix: string | undefined;
}

export function fakeHost(panelId = "panel-1"): FakeHost {
  const calls: { method: string; args: unknown[] }[] = [];
  const h: FakeHost = {
    panelId,
    initialFunctionTab: undefined,
    calls,
    exportHandler: undefined,
    settings: undefined,
    help: undefined,
    demo: false,
    suffix: undefined,
    setFunctionTabs: (...a) => void calls.push({ method: "setFunctionTabs", args: a }),
    setActiveFunctionTab: (...a) => void calls.push({ method: "setActiveFunctionTab", args: a }),
    clearFunctionTabs: () => void calls.push({ method: "clearFunctionTabs", args: [] }),
    setExportHandler: (handler, formats) => {
      calls.push({ method: "setExportHandler", args: [handler, formats] });
      h.exportHandler = handler;
    },
    setSettingsRenderer: (r) => {
      calls.push({ method: "setSettingsRenderer", args: [r] });
      h.settings = r;
    },
    setHelp: (help) => {
      calls.push({ method: "setHelp", args: [help] });
      h.help = help;
    },
    setTitleSuffix: (t) => {
      calls.push({ method: "setTitleSuffix", args: [t] });
      h.suffix = t;
    },
    setDemoData: (on) => {
      calls.push({ method: "setDemoData", args: [on] });
      h.demo = on;
    },
    setBusy: (b) => void calls.push({ method: "setBusy", args: [b] }),
    setRefreshHandler: (r) => void calls.push({ method: "setRefreshHandler", args: [r] }),
  };
  return h;
}

export interface StubLayer extends DrawingLayer {
  readonly host: DrawingLayerHost;
  /** The series the layer is bound to (host.series until rebindSeries). */
  series: ISeriesApi<SeriesType>;
  readonly log: string[];
  /** Keys the stub consumes (handleKey returns true). */
  consume: Set<string>;
  undoable: boolean;
  redoable: boolean;
  disposed: boolean;
  /** Work done per repaint (e.g. 200 drawings' colour resolution in the perf test). */
  onRepaint: (() => void) | null;
}

export const stubLayers: StubLayer[] = [];

/** A no-op drawing layer implementing the frozen layer contract. */
export function createStubLayer(host: DrawingLayerHost): StubLayer {
  const layer: StubLayer = {
    host,
    series: host.series,
    log: [],
    consume: new Set(),
    undoable: false,
    redoable: false,
    disposed: false,
    onRepaint: null,
    async setContext(next) {
      layer.log.push(`setContext:${next.figi}|${next.scope}|${next.mode}`);
    },
    handleKey(ev) {
      layer.log.push(`key:${ev.key}`);
      return layer.consume.has(ev.key);
    },
    setMagnet(mode) {
      layer.log.push(`magnet:${mode}`);
    },
    undo() {
      layer.log.push("undo");
      return layer.undoable;
    },
    redo() {
      layer.log.push("redo");
      return layer.redoable;
    },
    canUndo: () => layer.undoable,
    canRedo: () => layer.redoable,
    repaint() {
      layer.log.push("repaint");
      layer.onRepaint?.();
    },
    setVisible(v) {
      layer.log.push(`visible:${v}`);
    },
    rebindSeries(series) {
      layer.log.push("rebindSeries");
      layer.series = series;
    },
    items: () => [],
    async flush() {
      layer.log.push("flush");
    },
    dispose() {
      layer.log.push("dispose");
      layer.disposed = true;
    },
  };
  stubLayers.push(layer);
  return layer;
}
