// @vitest-environment jsdom
// SPEC-0008 §5 / §7: the 12-panel frame-budget harness. Twelve panels (3 QM, 3 G, 3 GIP, 3 DES) run on a
// "real" (non-mock) DataHub double; 500 ticks/s arrive coalesced into 16 ms Arrow batches (≈ 8.33 ticks
// per batch); G starts with a 100,000-bar Arrow history. The measured quantity is the main-thread work
// per batch: delivering every Arrow frame to its subscribers plus running the animation frame the
// widgets schedule. jsdom has no canvas and no Perspective worker, so Lightweight Charts and the shared
// Perspective engine are the pack's recording doubles: the numbers cover pack code (decode, bar and
// grid hand-off, DOM text updates), not the chart paint or the worker. Metrics are printed as
// `webview_frame_p95_ms=<n>` and `arrow_ipc_100k_ms=<n>` for the handoff.
// Wall-clock gates (owner #77): every test retries once; budgets are never loosened. The frame budget
// keeps its §5 p95 (400 batches); the decode gate uses the median; the focused gates use p95 over 400.
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { decodeOhlcvArrow, encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { allocBars, type Bars } from "../chart/core/types";
import { mountChart } from "../chart/widget";
import { encodeQuotes, type QuoteRow } from "../data/arrow";
import { DEMO_SECURITIES, type DemoSecurity } from "../data/demo-securities";
import { demoDataset, demoOhlcv } from "../data/fixtures";
import { createMemoryUserState } from "../data/user-state";
import type { FreshnessMeta } from "../data/types";
import { mountDes } from "../des/index";
import { LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists/doc";
import { mountQm } from "../qm/index";
import { defineFakeViewer } from "../__tests__/helpers/qm-fakes";
import { lwc, type FakeChart } from "../__tests__/helpers/fake-lwc";

vi.mock("lightweight-charts", async () => (await import("../__tests__/helpers/fake-lwc")).fakeLightweightCharts());
vi.mock("../../../ui/engines/perspective", async () => (await import("../__tests__/helpers/qm-fakes")).fakePerspectiveModule());

const FRAME_BUDGET_MS = 16.67;
const FOCUSED_BUDGET_MS = 8.33;
const TICKS_PER_SECOND = 500;
const BATCH_MS = 16;
const WARMUP_BATCHES = 40;
const MEASURED_BATCHES = 400;
const HISTORY_BARS = 100_000;

function out(line: string): void {
  (globalThis as unknown as { process: { stdout: { write(s: string): void } } }).process.stdout.write(`${line}\n`);
}

function p95(samples: readonly number[]): number {
  const s = [...samples].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.ceil(0.95 * s.length) - 1)] ?? Number.NaN;
}

function median(samples: readonly number[]): number {
  const s = [...samples].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)] ?? Number.NaN;
}

/** 100,000 weekday daily bars ending on the demo session, around `base`. */
function longHistory(base: number): Bars {
  const b = allocBars(HISTORY_BARS);
  const end = Date.UTC(2026, 11, 7) / 1000;
  let t = end;
  const times: number[] = [];
  while (times.length < HISTORY_BARS) {
    const wd = new Date(t * 1000).getUTCDay();
    if (wd !== 0 && wd !== 6) times.push(t);
    t -= 86_400;
  }
  times.reverse();
  let c = base;
  for (let i = 0; i < HISTORY_BARS; i++) {
    const o = c;
    c = Math.max(1, c * (1 + Math.sin(i * 0.37) * 0.01));
    b.time[i] = times[i] ?? Number.NaN;
    b.open[i] = o;
    b.high[i] = Math.max(o, c) * 1.004;
    b.low[i] = Math.min(o, c) * 0.996;
    b.close[i] = c;
    b.volume[i] = 1_000_000 + (i % 997) * 1000;
  }
  return b;
}

/** A non-mock DataHub double: multi-subscriber topics, Arrow history and core datasets. */
function realHub(history: ArrayBuffer): DataHubClient & { emit(topic: string, buf: ArrayBuffer): void; topics(): string[] } {
  const subs = new Map<string, Set<(b: ArrayBuffer, m: FreshnessMeta) => void>>();
  return {
    subscribeTopic(topic, cb) {
      let set = subs.get(topic);
      if (set === undefined) {
        set = new Set();
        subs.set(topic, set);
      }
      set.add(cb);
      return Promise.resolve(async () => {
        subs.get(topic)?.delete(cb);
      });
    },
    queryArrowBatch(request: ArrowQueryRequest) {
      if (request.kind === "ohlcv") {
        if (request.interval === undefined || request.interval === "1d") return Promise.resolve(history);
        return Promise.resolve(demoOhlcv(request.figi, request.interval));
      }
      if (request.kind === "dataset") {
        const buf = demoDataset(request.dataset, request.key, request.params, request.asOfUtc);
        return buf === null ? Promise.reject({ kind: "not_ready", detail: { component: "fetch_dataset_arrow" } }) : Promise.resolve(buf);
      }
      return Promise.reject({ kind: "not_ready", detail: { component: "test" } });
    },
    executeControlCommand<T>(): Promise<T> {
      return Promise.reject(new Error("not supported"));
    },
    emit(topic, buf) {
      const meta: FreshnessMeta = { code: "A", sourceProvider: "datahub", updatedAtUtc: new Date().toISOString() };
      for (const cb of subs.get(topic) ?? []) cb(buf, meta);
    },
    topics() {
      return [...subs.entries()].filter(([, s]) => s.size > 0).map(([t]) => t);
    },
  };
}

interface Raf {
  flush(): number;
}

function stubRaf(): Raf {
  let frames: { id: number; cb: FrameRequestCallback }[] = [];
  let next = 1;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback): number => {
    const id = next++;
    frames.push({ id, cb });
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number): void => {
    frames = frames.filter((f) => f.id !== id);
  });
  return {
    flush() {
      const run = frames;
      frames = [];
      for (const f of run) f.cb(performance.now());
      return run.length;
    },
  };
}

async function settle(rounds = 300): Promise<void> {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    if (i % 20 === 19) await new Promise<void>((r) => setTimeout(r, 0));
  }
}

function ctxFor(hub: DataHubClient, panelId: string, code: string, sec: DemoSecurity | undefined, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  const ctx: WidgetMountContext = {
    panelId,
    commandCode: code === "GIP5" ? "GIP" : code,
    invokedCode: code,
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: () => undefined,
    onNavigateSymbol: () => undefined,
    ...extra,
  };
  if (sec !== undefined) {
    ctx.canonicalFigi = sec.figi;
    ctx.symbolDisplay = sec.symbol;
  }
  return ctx;
}

/** Drives `batches` 16 ms batches at 500 ticks/s over every subscribed quote topic; returns per-batch ms. */
function drive(hub: ReturnType<typeof realHub>, raf: Raf, batches: number, startBatch: number): number[] {
  const topics = hub.topics().filter((t) => t.startsWith("market:quote:"));
  const last = new Map<string, number>();
  for (const t of topics) {
    const figi = t.slice("market:quote:".length);
    last.set(t, DEMO_SECURITIES.find((s) => s.figi === figi)?.basePrice ?? 100);
  }
  const samples: number[] = [];
  let carry = 0;
  let cursor = 0;
  for (let b = 0; b < batches; b++) {
    carry += (TICKS_PER_SECOND * BATCH_MS) / 1000;
    const ticks = Math.floor(carry);
    carry -= ticks;
    const byTopic = new Map<string, QuoteRow[]>();
    const tsNs = (Date.UTC(2026, 11, 7, 15, 45, 1) + (startBatch + b) * BATCH_MS) * 1_000_000;
    for (let k = 0; k < ticks && topics.length > 0; k++) {
      const topic = topics[cursor % topics.length] as string;
      cursor++;
      const px = (last.get(topic) ?? 100) * (1 + (((cursor * 7919) % 13) - 6) * 0.0001);
      last.set(topic, px);
      const rows = byTopic.get(topic) ?? [];
      rows.push({ figi: topic.slice("market:quote:".length), tsNs, bid: px - 0.01, ask: px + 0.01, last: px, bidSize: 100, askSize: 200, volume: 1_000_000 + cursor });
      byTopic.set(topic, rows);
    }
    // Coalescing (Rust side) builds the Arrow batches before the WebView sees them: not main-thread work.
    const frames = [...byTopic.entries()].map(([topic, rows]) => [topic, encodeQuotes(rows)] as const);
    const t0 = performance.now();
    for (const [topic, buf] of frames) hub.emit(topic, buf);
    raf.flush();
    samples.push(performance.now() - t0);
  }
  return samples;
}

const handles: { unmount(): void }[] = [];
let raf: Raf;
let historyBuf: ArrayBuffer;

beforeAll(() => {
  defineFakeViewer();
  raf = stubRaf();
  historyBuf = encodeOhlcvArrow(longHistory(364));
});

const containers: HTMLElement[] = [];

/** Unmounts every panel and drops its container (also run first by each test, so a retry starts clean). */
function cleanUp(): void {
  for (const h of handles.splice(0)) h.unmount();
  for (const el of containers.splice(0)) el.remove();
}

afterAll(() => {
  cleanUp();
  vi.unstubAllGlobals();
});

function container(): HTMLElement {
  const el = document.createElement("div");
  containers.push(el);
  el.style.setProperty("width", "960px");
  el.style.setProperty("height", "540px");
  document.body.append(el);
  return el;
}

describe("frame budget (§5, §7 perf/frame_budget.test.ts)", () => {
  it("Arrow decode of the 100,000-bar history < 8.33 ms (arrow_ipc_100k_ms)", { retry: 1 }, () => {
    for (let i = 0; i < 3; i++) decodeOhlcvArrow(historyBuf);
    const samples: number[] = [];
    for (let i = 0; i < 9; i++) {
      const t0 = performance.now();
      const bars = decodeOhlcvArrow(historyBuf);
      samples.push(performance.now() - t0);
      expect(bars.length).toBe(HISTORY_BARS);
    }
    const ms = median(samples);
    out(`arrow_ipc_100k_ms=${ms.toFixed(3)}`);
    expect(ms).toBeLessThan(FOCUSED_BUDGET_MS);
  });

  it("12 panels (3 QM, 3 G, 3 GIP, 3 DES) at 500 ticks/s in 16 ms batches: main-thread p95 < 16.67 ms (webview_frame_p95_ms)", { retry: 1, timeout: 60_000 }, async () => {
    cleanUp();
    const hub = realHub(historyBuf);
    const secs = DEMO_SECURITIES.filter((s) => s.exchangeMic.startsWith("X") && s.symbol !== "SHEL");
    const pick = (i: number): DemoSecurity => secs[i % secs.length] as DemoSecurity;
    const lists = [secs.slice(0, 6), secs.slice(4, 10), secs.slice(2, 12)];
    for (let i = 0; i < 3; i++) {
      const name = `L${i}`;
      const store = createMemoryUserState([
        [LISTS_NS, ORDER_KEY, JSON.stringify([name])],
        [LISTS_NS, name, serializeListDoc({ v: 1, name, items: (lists[i] ?? []).map((s) => ({ figi: s.figi, symbol: s.symbol })), cols: null })],
      ]);
      handles.push(mountQm(container(), ctxFor(hub, `qm-${i}`, "QM", undefined, { userState: store })));
    }
    const gPanels: HTMLElement[] = [];
    for (let i = 0; i < 3; i++) {
      const el = container();
      gPanels.push(el);
      handles.push(mountChart(el, ctxFor(hub, `g-${i}`, "G", pick(i), { userState: createMemoryUserState() })));
    }
    for (let i = 0; i < 3; i++) handles.push(mountChart(container(), ctxFor(hub, `gip-${i}`, "GIP", pick(i + 3), { userState: createMemoryUserState() })));
    for (let i = 0; i < 3; i++) handles.push(mountDes(container(), ctxFor(hub, `des-${i}`, "DES", pick(i + 6), { userState: createMemoryUserState() })));
    await settle();
    raf.flush();
    expect(handles).toHaveLength(12);
    // The three G panels really hold the 100,000-bar history: each chart's main (first pane-0) series.
    const chartIn = (el: HTMLElement): FakeChart | undefined => lwc.liveCharts().find((c) => el.contains(c.container));
    const gLengths = gPanels.map((el) => chartIn(el)?.series.find((s) => !s.removed && s.paneIndex === 0)?.data.length);
    expect(gLengths).toEqual([HISTORY_BARS, HISTORY_BARS, HISTORY_BARS]);
    const topics = hub.topics().filter((t) => t.startsWith("market:quote:"));
    expect(topics.length).toBeGreaterThanOrEqual(9);

    drive(hub, raf, WARMUP_BATCHES, 0);
    const samples = drive(hub, raf, MEASURED_BATCHES, WARMUP_BATCHES);
    const v = p95(samples);
    out(`webview_frame_p95_ms=${v.toFixed(3)} (12 panels, ${topics.length} quote topics, ${MEASURED_BATCHES} batches, median ${median(samples).toFixed(3)} ms)`);
    expect(v).toBeLessThan(FRAME_BUDGET_MS);
  });

  it("a single focused G (100,000 bars) and a single focused QM each stay < 8.33 ms p95", { retry: 1, timeout: 60_000 }, async () => {
    cleanUp();
    for (const code of ["G", "QM"] as const) {
      const hub = realHub(historyBuf);
      const sec = DEMO_SECURITIES[1] as DemoSecurity;
      const handle =
        code === "G"
          ? mountChart(container(), ctxFor(hub, "focus-g", "G", sec, { userState: createMemoryUserState() }))
          : mountQm(
              container(),
              ctxFor(hub, "focus-qm", "QM", undefined, {
                userState: createMemoryUserState([
                  [LISTS_NS, ORDER_KEY, JSON.stringify(["F"])],
                  [LISTS_NS, "F", serializeListDoc({ v: 1, name: "F", items: DEMO_SECURITIES.map((s) => ({ figi: s.figi, symbol: s.symbol })), cols: null })],
                ]),
              }),
            );
      handles.push(handle);
      await settle();
      raf.flush();
      drive(hub, raf, WARMUP_BATCHES, 0);
      const samples = drive(hub, raf, MEASURED_BATCHES, WARMUP_BATCHES);
      const v = p95(samples);
      out(`focused_${code.toLowerCase()}_p95_ms=${v.toFixed(3)}`);
      expect(v).toBeLessThan(FOCUSED_BUDGET_MS);
      handle.unmount();
      handles.splice(handles.indexOf(handle), 1);
    }
  });
});
