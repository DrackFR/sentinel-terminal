// @vitest-environment jsdom
// SPEC-0016 §7 M1 Featured tests: seven cards in the fixed order with deterministic thumbnails
// (identical canvas call hashes across two renders), chips and Example | Guide links; Example opens
// the built-in `.CODE`, Guide opens the article. First paint is asserted as deterministic work done
// (A1.1 P-6; no wall clock here): the synchronous mount builds exactly 7 cards, paints 0 thumbnails,
// runs 0 demo generators and makes no layout read; after the idle slices exactly 7 thumbnails are
// painted, each once, within a draw-call bound. The timing proxy is `perf/featured.perf.test.ts`.
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEMO_APPS } from "../demo/apps";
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

function stubCanvas(): void {
  HTMLCanvasElement.prototype.getContext = function getContext(this: HTMLCanvasElement, id: string) {
    if (id !== "2d") return null;
    return recordingContext(this);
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

beforeEach(() => {
  stubCanvas();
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

// ---- Work-done bounds (A1.1 P-6), recorded in the PR ----
/** Cards built by the synchronous mount (one per sample, never rebuilt when the catalogue arrives). */
const CARD_MOUNTS = 7;
/** Thumbnails painted (2D contexts obtained) before mount returns. */
const SYNC_THUMB_PAINTS = 0;
/** Demo generator runs at mount (and ever, for the gallery). */
const GENERATOR_RUNS_AT_MOUNT = 0;
/** Forced layout reads (getBoundingClientRect, client*, offset*, scroll*) during the first paint. */
const LAYOUT_READS_AT_MOUNT = 0;
/** getComputedStyle calls during the first paint (token reads happen in the thumbnail slices). */
const STYLE_READS_AT_MOUNT = 0;
/** Elements of the first paint (header, 7 cards with their chips and links). */
const MAX_ELEMENTS_AT_MOUNT = 200;
/** Draw calls per thumbnail on the counting stub (every painter draws real content). The maximum is
 *  set by .ECODASH: the world outline at miniature scale (vertices < 1 px apart skipped) is ~6.8k calls. */
const MIN_DRAW_CALLS_PER_THUMB = 40;
const MAX_DRAW_CALLS_PER_THUMB = 8_000;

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
  // §5 item 2 work-done bounds for "Featured gallery first paint incl. 7 thumbnails < 150 ms".
  it(`first paint work: mount builds ${CARD_MOUNTS} cards with ${SYNC_THUMB_PAINTS} thumbnail paints, ${GENERATOR_RUNS_AT_MOUNT} generator runs and ${LAYOUT_READS_AT_MOUNT} layout reads; then exactly ${CARD_MOUNTS} thumbnails, each painted once, ≤ ${MAX_DRAW_CALLS_PER_THUMB} draw calls each`, async () => {
    clearThumbnailCache();
    // Counting 2D stub: contexts handed out per canvas and draw calls per canvas.
    const contexts = new Map<HTMLCanvasElement, number>();
    const draws = new Map<HTMLCanvasElement, number>();
    HTMLCanvasElement.prototype.getContext = function getContext(this: HTMLCanvasElement, id: string) {
      if (id !== "2d") return null;
      contexts.set(this, (contexts.get(this) ?? 0) + 1);
      const props: Record<string, unknown> = {};
      return new Proxy(props, {
        get: (_t, prop) => {
          if (typeof prop !== "string") return undefined;
          if (prop in props) return props[prop];
          if (prop === "measureText") return (t: string) => ({ width: t.length * 5.6 });
          return () => {
            draws.set(this, (draws.get(this) ?? 0) + 1);
          };
        },
        set: (_t, prop, value: unknown) => {
          props[String(prop)] = value;
          return true;
        },
      }) as unknown as CanvasRenderingContext2D;
    } as typeof HTMLCanvasElement.prototype.getContext;
    // Demo generators must never run for the gallery.
    const generators = DEMO_APPS.map((a) => vi.spyOn(a, "generate"));
    const generated = (): number => generators.reduce((n, s) => n + s.mock.calls.length, 0);
    // Forced layout / style reads.
    let layoutReads = 0;
    const count = <T extends object>(proto: T, prop: string): void => {
      const d = Object.getOwnPropertyDescriptor(proto, prop);
      if (d === undefined) return;
      if (typeof d.value === "function") vi.spyOn(proto as Record<string, () => unknown>, prop).mockImplementation(function (this: unknown, ...args: unknown[]) {
        layoutReads += 1;
        return (d.value as (...a: unknown[]) => unknown).apply(this, args);
      });
      else if (d.get !== undefined) vi.spyOn(proto as Record<string, unknown>, prop, "get").mockImplementation(function (this: unknown) {
        layoutReads += 1;
        return (d.get as () => unknown).call(this);
      });
    };
    for (const p of ["getBoundingClientRect", "getClientRects", "clientWidth", "clientHeight", "clientTop", "clientLeft", "scrollWidth", "scrollHeight", "scrollTop", "scrollLeft"]) count(Element.prototype, p);
    for (const p of ["offsetWidth", "offsetHeight", "offsetTop", "offsetLeft", "offsetParent", "innerText"]) count(HTMLElement.prototype, p);
    const gcs = vi.spyOn(window, "getComputedStyle");
    const articles = vi.spyOn(document, "createElement");

    const box = document.createElement("div");
    document.body.append(box);
    articles.mockClear();
    const m = mountFeatured(box, fakeEnv({ command: [], help: [] }));
    // ---- synchronous first paint ----
    const cardMounts = articles.mock.calls.filter(([tag]) => String(tag) === "article").length;
    const syncReads = layoutReads;
    const syncStyleReads = gcs.mock.calls.length;
    expect(cardMounts).toBe(CARD_MOUNTS);
    expect(box.querySelectorAll(".sq-fcard")).toHaveLength(CARD_MOUNTS);
    expect([...contexts.values()].reduce((a, b) => a + b, 0)).toBe(SYNC_THUMB_PAINTS);
    expect(generated()).toBe(GENERATOR_RUNS_AT_MOUNT);
    expect(syncReads).toBe(LAYOUT_READS_AT_MOUNT);
    expect(syncStyleReads).toBe(STYLE_READS_AT_MOUNT);
    // DOM size of the first paint is bounded.
    expect(box.querySelectorAll("*").length).toBeLessThanOrEqual(MAX_ELEMENTS_AT_MOUNT);

    // ---- catalogue text and the idle slices ----
    await m.ready;
    expect(articles.mock.calls.filter(([tag]) => String(tag) === "article").length).toBe(CARD_MOUNTS);
    await m.thumbnails;
    const canvases = [...box.querySelectorAll<HTMLCanvasElement>(".sq-fcard canvas")];
    expect(canvases).toHaveLength(CARD_MOUNTS);
    for (const c of canvases) {
      expect(contexts.get(c), c.dataset["code"]).toBe(1);
      expect(draws.get(c) ?? 0, c.dataset["code"]).toBeGreaterThan(MIN_DRAW_CALLS_PER_THUMB);
      expect(draws.get(c) ?? 0, c.dataset["code"]).toBeLessThanOrEqual(MAX_DRAW_CALLS_PER_THUMB);
    }
    expect(contexts.size).toBe(CARD_MOUNTS);
    expect(generated()).toBe(0);
    expect(layoutReads).toBe(LAYOUT_READS_AT_MOUNT);
    expect(box.querySelector<HTMLElement>('[data-sq-panel="featured"]')?.dataset["busy"]).toBeUndefined();
    m.unmount();
  });

  it("thumbnails come from the precomputed fixture: painting all seven runs no generator", () => {
    clearThumbnailCache();
    const generators = DEMO_APPS.map((a) => vi.spyOn(a, "generate"));
    for (const code of FEATURED_CODES) expect(paintThumbnail(document.createElement("canvas"), code), code).toBe(true);
    expect(generators.reduce((n, s) => n + s.mock.calls.length, 0)).toBe(0);
  });

  it("cards paint before their thumbnails: skeletons first, then progressively painted miniatures", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountFeatured(box, fakeEnv({ command: [], help: [] }));
    // The cards exist as soon as mount returns; every thumbnail is still the (CSS) skeleton.
    const canvases = [...box.querySelectorAll<HTMLCanvasElement>(".sq-fcard canvas")];
    expect(canvases).toHaveLength(7);
    expect(canvases.every((c) => c.dataset["state"] === "loading" && c.getAttribute("aria-busy") === "true")).toBe(true);
    expect(box.querySelectorAll(".sq-fcard__frame.is-loading")).toHaveLength(7);
    expect(box.querySelector<HTMLElement>('[data-sq-panel="featured"]')?.dataset["busy"]).toBe("true");
    await m.ready;
    await m.thumbnails;
    expect(canvases.every((c) => c.dataset["state"] === "painted" && !c.hasAttribute("aria-busy"))).toBe(true);
    expect(box.querySelectorAll(".sq-fcard__frame.is-loading")).toHaveLength(0);
    expect(box.querySelector<HTMLElement>('[data-sq-panel="featured"]')?.dataset["busy"]).toBeUndefined();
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
