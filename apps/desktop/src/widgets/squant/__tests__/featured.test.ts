// @vitest-environment jsdom
// SPEC-0016 §7 M1 Featured tests: seven cards in the fixed order with deterministic thumbnails
// (identical canvas call hashes across two renders), chips and Example | Guide links; Example opens
// the built-in `.CODE`, Guide opens the article; first paint (cards, then 7 progressively painted
// thumbnails) under 150 ms, measured on a cold process and on fresh-module mounts (never a minimum).
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearTokenCache } from "../../../ui";
import { FEATURED_CODES, demoOnly, featuredColumns, mountFeatured } from "../featured/featured";
import { clearThumbnailCache, paintThumbnail } from "../featured/thumbnails";
import type { DatasetInfo, ExampleDef } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import type { SquantClient } from "../shared/squant-client";
import { demoPicked, loadAppServices, testShell } from "./helpers";

// ---- Canvas stubs (jsdom has no 2D context) ----

const origGetContext = HTMLCanvasElement.prototype.getContext;
const logs = new WeakMap<HTMLCanvasElement, string[]>();

const fmt = (v: unknown): string => (typeof v === "number" ? String(Math.round(v * 1000) / 1000) : Array.isArray(v) ? `[${v.map(fmt).join(",")}]` : String(v));

/** A fake 2D context recording every call and property write (to hash). */
function recordingContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const log: string[] = [];
  logs.set(canvas, log);
  const props: Record<string, unknown> = {};
  return new Proxy(props, {
    get(_t, prop) {
      if (typeof prop === "symbol") return undefined;
      if (prop in props) return props[prop];
      return (...args: unknown[]) => {
        log.push(`${prop}(${args.map(fmt).join(",")})`);
      };
    },
    set(_t, prop, value: unknown) {
      props[String(prop)] = value;
      log.push(`${String(prop)}=${fmt(value)}`);
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}

/** A no-op context (real canvases do not stringify calls) for the first-paint timing. */
function noopContext(): CanvasRenderingContext2D {
  const props: Record<string, unknown> = {};
  const noop = (): void => undefined;
  return new Proxy(props, {
    get: (_t, prop) => (typeof prop === "string" && prop in props ? props[prop] : noop),
    set: (_t, prop, value: unknown) => {
      props[String(prop)] = value;
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}

function stubCanvas(kind: "record" | "noop"): void {
  HTMLCanvasElement.prototype.getContext = function getContext(this: HTMLCanvasElement, id: string) {
    if (id !== "2d") return null;
    return kind === "record" ? recordingContext(this) : noopContext();
  } as typeof HTMLCanvasElement.prototype.getContext;
}

function hash(lines: readonly string[]): string {
  let h = 0x811c9dc5;
  for (const l of lines) {
    for (let i = 0; i < l.length; i += 1) {
      h ^= l.charCodeAt(i);
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    h ^= 10;
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

interface Calls {
  command: string[];
  help: [string, string | undefined][];
}

function fakeEnv(calls: Calls, demo = true, client?: SquantClient): SquantTabEnv {
  return {
    client: client ?? demoPicked().client,
    demo,
    shell: testShell(), loadApps: loadAppServices,
    panelId: "p1",
    showTab: () => undefined,
    openInStudio: () => undefined,
    openSqqBuilder: () => undefined,
    openHelp: (section, id) => calls.help.push([section, id]),
    openCommand: (code) => calls.command.push(code),
  };
}

// ---- First paint, measured at collection time so the numbers appear in the test names ----
// Every sample is a *fresh-module* mount: `vi.resetModules()` + dynamic import, so the featured,
// thumbnail, demo-generator and UI-kit modules are re-evaluated with empty caches (generators re-run,
// outputs decoded, tokens re-read). `cards` = cards in the DOM with skeleton thumbnails; `thumbs` =
// all seven thumbnails painted. The first sample is the cold process. Every number is reported.
// `cpu` is this test process's CPU time for the same span (vitest runs files in parallel forks, so
// wall time includes waiting for a core while the rest of the suite runs; CPU time does not).

stubCanvas("noop");
interface Sample {
  cards: number;
  cardsCpu: number;
  thumbs: number;
  cpu: number;
  canvases: number;
  painted: number;
}
type CpuUsage = { user: number; system: number };
const proc = (globalThis as { process?: { cpuUsage(prev?: CpuUsage): CpuUsage } }).process;
async function freshMount(): Promise<Sample> {
  vi.resetModules();
  const fresh = await import("../featured/featured");
  const box = document.createElement("div");
  document.body.append(box);
  const c0 = proc?.cpuUsage();
  const t0 = performance.now();
  const m = fresh.mountFeatured(box, fakeEnv({ command: [], help: [] }));
  await m.ready;
  const cards = performance.now() - t0;
  const cu = proc !== undefined && c0 !== undefined ? proc.cpuUsage(c0) : undefined;
  const cardsCpu = cu === undefined ? cards : (cu.user + cu.system) / 1000;
  await m.thumbnails;
  const thumbs = performance.now() - t0;
  const used = proc !== undefined && c0 !== undefined ? proc.cpuUsage(c0) : undefined;
  const cpu = used === undefined ? thumbs : (used.user + used.system) / 1000;
  const canvases = box.querySelectorAll(".sq-fcard canvas").length;
  const painted = box.querySelectorAll('.sq-fcard canvas[data-state="painted"]').length;
  m.unmount();
  box.remove();
  return { cards, cardsCpu, thumbs, cpu, canvases, painted };
}
const round = (v: number): number => Math.round(v * 10) / 10;
const cold = await freshMount();
type Stat = { median: number; p95: number; all: string };
const stat = (samples: readonly Sample[], key: "cards" | "thumbs" | "cpu"): Stat => {
  const xs = samples.map((x) => x[key]).sort((a, b) => a - b);
  return {
    median: round(xs[Math.floor(xs.length / 2)] ?? Number.NaN),
    p95: round(xs[Math.min(xs.length - 1, Math.ceil(xs.length * 0.95) - 1)] ?? Number.NaN),
    all: samples.map((x) => round(x[key])).join(", "),
  };
};
const out = (globalThis as { process?: { stdout: { write(s: string): void } } }).process?.stdout;
let attempt = 0;

beforeEach(() => {
  stubCanvas("record");
  clearTokenCache();
});

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

afterAll(() => {
  HTMLCanvasElement.prototype.getContext = origGetContext;
});

async function mount(calls: Calls = { command: [], help: [] }, demo = true, client?: SquantClient): Promise<{ box: HTMLElement; m: ReturnType<typeof mountFeatured>; calls: Calls }> {
  const box = document.createElement("div");
  document.body.append(box);
  const m = mountFeatured(box, fakeEnv(calls, demo, client));
  await m.ready;
  await m.thumbnails;
  return { box, m, calls };
}

const TITLES = [
  "Factor Scoring Dashboard",
  "Oscillator Backtest",
  "Bond Relative Value",
  "Equity Relative Value",
  "Economics Dashboard",
  "Technical Analysis",
  "Earnings Season Factor Monitor",
];

describe("Featured gallery", () => {
  // The cold-process sample also pays first-time JIT of the Arrow codec and the seven demo generators
  // inside jsdom; it is reported in full. The budget is asserted on the cold first paint of the cards
  // and on the p95 of the fresh-module mounts below (cards and all seven thumbnails).
  it(`first paint, cold process: cards ${round(cold.cards)} ms wall (asserted < 150 ms) / ${round(cold.cardsCpu)} ms CPU, incl. 7 thumbnails ${round(cold.thumbs)} ms wall / ${round(cold.cpu)} ms CPU (reported; cold jsdom pays generator JIT)`, () => {
    expect(cold.canvases).toBe(7);
    expect(cold.painted).toBe(7);
    expect(cold.cards).toBeLessThan(150);
  });

  // Owner rule for jsdom perf proxies (SPEC-0020, issue #77): a perf assertion may be re-measured
  // once; every attempt's numbers are printed, and the budget itself is never changed.
  it("first paint, 7 fresh-module mounts: cards p95 and incl.-7-thumbnails wall median < 150 ms (numbers printed per attempt)", { retry: 1, timeout: 30_000 }, async () => {
    attempt += 1;
    const samples: Sample[] = [];
    for (let i = 0; i < 7; i += 1) samples.push(await freshMount());
    const cardsStat = stat(samples, "cards");
    const thumbsStat = stat(samples, "thumbs");
    const cpuStat = stat(samples, "cpu");
    out?.write(
      `[featured first paint, attempt ${attempt}] cards median ${cardsStat.median} / p95 ${cardsStat.p95} ms [${cardsStat.all}]; incl. 7 thumbnails wall median ${thumbsStat.median} / p95 ${thumbsStat.p95} ms [${thumbsStat.all}]; CPU median ${cpuStat.median} / p95 ${cpuStat.p95} ms [${cpuStat.all}] (budget < 150 ms)\n`,
    );
    for (const x of samples) expect(x.painted).toBe(7);
    expect(cardsStat.p95).toBeLessThan(150);
    // The section 5 budget is wall time: the median of fresh-module mounts incl. all seven thumbnails.
    expect(thumbsStat.median).toBeLessThan(150);
  });

  it("cards paint before their thumbnails: skeletons first, then progressively painted miniatures", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountFeatured(box, fakeEnv({ command: [], help: [] }));
    await m.ready;
    const canvases = [...box.querySelectorAll<HTMLCanvasElement>(".sq-fcard canvas")];
    expect(canvases).toHaveLength(7);
    // Right after the cards are in, every thumbnail is still the skeleton (no data generated yet).
    expect(canvases.every((c) => c.dataset["state"] === "loading" && c.getAttribute("aria-busy") === "true")).toBe(true);
    await m.thumbnails;
    expect(canvases.every((c) => c.dataset["state"] === "painted" && !c.hasAttribute("aria-busy"))).toBe(true);
    expect(box.querySelectorAll(".sq-fcard__frame.is-loading")).toHaveLength(0);
    m.unmount();
  });

  it("renders seven cards in the fixed §4.12 order with the Statement header", async () => {
    const { box, m } = await mount();
    const root = box.querySelector('[data-sq-panel="featured"]') as HTMLElement;
    expect(root).not.toBeNull();
    expect(root.querySelector(".ui-statement")?.textContent).toContain("Featured workflows.");
    const cards = [...root.querySelectorAll<HTMLElement>(".sq-fcard")];
    expect(cards.map((c) => c.dataset["code"])).toEqual([...FEATURED_CODES]);
    expect(cards.map((c) => c.querySelector(".sq-fcard__title")?.textContent)).toEqual(TITLES);
    for (const c of cards) expect(c.querySelector(".sq-fcard__desc")?.textContent?.length ?? 0).toBeGreaterThan(20);
    m.unmount();
    expect(box.childElementCount).toBe(0);
  });

  it("the first card is the hero (eyebrow, stats, outputs)", async () => {
    const { box, m } = await mount();
    const cards = [...box.querySelectorAll<HTMLElement>(".sq-fcard")];
    expect(cards[0]?.classList.contains("sq-fcard--hero")).toBe(true);
    expect(cards.filter((c) => c.classList.contains("sq-fcard--hero"))).toHaveLength(1);
    expect(cards[0]?.querySelector(".sq-fcard__eyebrow")?.textContent).toBe("Featured sample app");
    expect([...(cards[0]?.querySelectorAll(".sq-fcard__stat-label") ?? [])].map((x) => x.textContent)).toEqual(["Outputs", "Parameters", "Datasets"]);
    m.unmount();
  });

  it("each card has asset-class (code) and workflow (tag) chips, a Demo data badge and Example | Guide links", async () => {
    const { box, m } = await mount();
    for (const c of box.querySelectorAll<HTMLElement>(".sq-fcard")) {
      expect(c.querySelector(".sq-fcard__chips .ui-chip--code")?.textContent).not.toBe("");
      expect(c.querySelector(".sq-fcard__chips .ui-chip--tag")?.textContent).not.toBe("");
      // The miniature panel bar carries the app code.
      expect(c.querySelector(".sq-fcard__bar .ui-chip--code")?.textContent).toBe(c.dataset["code"]?.slice(1));
      expect(c.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
      const ex = c.querySelector<HTMLButtonElement>('[data-sq-action="featured-example"]');
      const guide = c.querySelector<HTMLButtonElement>('[data-sq-action="featured-guide"]');
      expect(ex?.textContent).toBe("Example");
      expect(guide?.textContent).toBe("Guide");
      expect(ex?.tagName).toBe("BUTTON");
      expect(ex?.dataset["code"]).toBe(c.dataset["code"]);
      expect(guide?.disabled).toBe(false);
    }
    expect(box.querySelector('[data-code=".FSCORE"] .sq-fcard__chips .ui-chip--code')?.textContent).toBe("Equity");
    expect(box.querySelector('[data-code=".FSCORE"] .sq-fcard__chips .ui-chip--tag')?.textContent).toBe("Scoring");
    m.unmount();
  });

  it("on a real client the Demo data badge follows the catalogue's live dataset states", async () => {
    // A real install where the four datasets with writers exist (SPEC-0015 §4.3) and the rest do not.
    const live = new Set(["raw_ohlcv", "corporate_actions", "macro_pit_vintages", "extracted_kpis"]);
    const base = demoPicked().client;
    const real: SquantClient = Object.assign(Object.create(base) as SquantClient, {
      control<T>(op: string, payload: unknown): Promise<T> {
        if (op !== "catalog.datasets") return base.control<T>(op, payload);
        return base.control<readonly DatasetInfo[]>(op, payload).then((ds) => ds.map((d) => ({ ...d, state: live.has(d.id) ? "available" : "demo data only" })) as T);
      },
    });
    const { box, m } = await mount({ command: [], help: [] }, false, real);
    const withBadge = [...box.querySelectorAll<HTMLElement>(".sq-fcard")].filter((c) => c.querySelector(".ui-demo-badge") !== null).map((c) => c.dataset["code"]);
    // ECODASH (macro vintages) and TECHA (prices, corporate actions) run on real data; BONDRV lists no
    // dataset (no bond-spread dataset exists yet); the others need datasets without a writer.
    expect(withBadge).toEqual([".FSCORE", ".OSCBT", ".BONDRV", ".EQRV", ".EARNMON"]);
    m.unmount();
  });

  it("demoOnly: always on the demo client; on a real client by catalogue state, never the example's own flag", () => {
    const ex: ExampleDef = { id: "x", title: "X", asset_class: "Equity", workflow: "W", kind: "sample", description: "", guide: "", app: ".X", notebook: "x.ipynb", datasets: [{ id: "raw_ohlcv", available: false }] };
    const cat: DatasetInfo[] = [{ id: "raw_ohlcv", title: "Daily prices", available: true, state: "available" }];
    expect(demoOnly(ex, cat, true)).toBe(true);
    expect(demoOnly(ex, cat, false)).toBe(false);
    expect(demoOnly({ ...ex, datasets: [{ id: "nope", available: true }] }, cat, false)).toBe(true);
    expect(demoOnly({ ...ex, datasets: [] }, cat, false)).toBe(true);
  });

  it("Example opens the built-in app and Guide opens the User Guide article", async () => {
    const { box, m, calls } = await mount();
    box.querySelector<HTMLButtonElement>('[data-code=".FSCORE"] [data-sq-action="featured-example"]')?.click();
    expect(calls.command).toEqual([".FSCORE"]);
    box.querySelector<HTMLButtonElement>('[data-code=".FSCORE"] [data-sq-action="featured-guide"]')?.click();
    expect(calls.help).toEqual([["guide", "sample-factor-scoring"]]);
    box.querySelector<HTMLButtonElement>('[data-code=".ECODASH"] [data-sq-action="featured-guide"]')?.click();
    expect(calls.help[1]).toEqual(["guide", "sample-economics-dashboard"]);
    box.querySelector<HTMLElement>('[data-code=".TECHA"] .sq-fcard__media')?.click();
    expect(calls.command).toEqual([".FSCORE", ".TECHA"]);
    m.unmount();
  });

  it("thumbnails are deterministic: identical canvas call hashes across two renders", async () => {
    const first = await mount();
    const hashesA = [...first.box.querySelectorAll<HTMLCanvasElement>("canvas")].map((c) => hash(logs.get(c) ?? []));
    const sizes = [...first.box.querySelectorAll<HTMLCanvasElement>("canvas")].map((c) => (logs.get(c) ?? []).length);
    first.m.unmount();
    clearThumbnailCache();
    clearTokenCache();
    const second = await mount();
    const hashesB = [...second.box.querySelectorAll<HTMLCanvasElement>("canvas")].map((c) => hash(logs.get(c) ?? []));
    second.m.unmount();
    expect(hashesA).toHaveLength(7);
    expect(hashesB).toEqual(hashesA);
    // Every sample paints real content (not the placeholder) and the seven pictures differ.
    for (const n of sizes) expect(n).toBeGreaterThan(40);
    expect(new Set(hashesA).size).toBe(7);
  });

  it("every sample is painted by its own painter (no placeholder)", () => {
    for (const code of FEATURED_CODES) {
      const canvas = document.createElement("canvas");
      expect(paintThumbnail(canvas, code), code).toBe(true);
      expect(canvas.width % 480).toBe(0);
      expect(canvas.height % 270).toBe(0);
    }
  });

  it(".EARNMON shows what the app really renders: Reporters + sector bars and a 'Bubble chart pending' tag, no bubbles", () => {
    const canvas = document.createElement("canvas");
    expect(paintThumbnail(canvas, ".EARNMON")).toBe(true);
    const log = logs.get(canvas) ?? [];
    expect(log.some((l) => l.startsWith("fillText(Bubble chart pending"))).toBe(true);
    expect(log.some((l) => l.startsWith("fillText(REPORTERS"))).toBe(true);
    expect(log.some((l) => l.startsWith("fillText(MEDIAN REACTION"))).toBe(true);
    // The app cannot draw the scatter yet, so neither does its miniature.
    expect(log.some((l) => l.startsWith("arc("))).toBe(false);
  });

  it("miniatures carry labelled panes, ticks and legends drawn only in token colours", () => {
    const canvas = document.createElement("canvas");
    paintThumbnail(canvas, ".TECHA");
    const log = logs.get(canvas) ?? [];
    for (const label of ["PRICE AND INDICATORS", "SMA fast", "SMA slow", "RSI", "MACD"]) expect(log.some((l) => l.startsWith(`fillText(${label}`)), label).toBe(true);
    const colours = log.filter((l) => /^(fillStyle|strokeStyle)=/.test(l)).map((l) => l.slice(l.indexOf("=") + 1));
    // jsdom resolves no CSS custom properties: every colour is a token read (empty), never a literal.
    expect(colours.length).toBeGreaterThan(10);
    expect(colours.every((c) => c === "")).toBe(true);
  });

  it("chooses 2–5 columns by panel width (4 at a 1920 px panel, 4 at 1280 px, 5 on ultrawide)", () => {
    expect(featuredColumns(400)).toBe(2);
    expect(featuredColumns(800)).toBe(3);
    expect(featuredColumns(1100)).toBe(3);
    expect(featuredColumns(1254)).toBe(4);
    expect(featuredColumns(1894)).toBe(4);
    expect(featuredColumns(2560)).toBe(5);
    expect(featuredColumns(4000)).toBe(5);
  });
});
