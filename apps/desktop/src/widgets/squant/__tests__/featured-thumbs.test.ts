// @vitest-environment jsdom
// SPEC-0016 §4.12 / review round 3 (items 3 and nit 9): the Featured thumbnails are true miniatures of
// each sample app's MAIN output, drawn from a small precomputed fixture.
//  - The committed fixture equals what the seeded generators produce for the app's first run
//    (default params, the app's run as_of under the midnight rule). After a generator change,
//    regenerate it with:  SENTINEL_THUMB_FIXTURE=write npx vitest run src/widgets/squant/__tests__/featured-thumbs.test.ts
//  - Each fixture entry is the app's main view (§4.13 layout of its first tab), checked against
//    `demo/apps/specs.ts` and `apps/layouts.ts`.
//  - The ECODASH colour domain and scale-bar labels follow the Choropleth renderer's rule exactly.
import { describe, expect, it } from "vitest";
import { APP_LAYOUTS } from "../apps/layouts";
import { CHOROPLETH_RENDERER } from "../apps/renderers/choropleth";
import { findDemoApp } from "../demo/apps";
import { ECODASH_SPEC, SAMPLE_SPECS } from "../demo/apps/specs";
import { DEMO_BASE_SEED } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
import { choroDomain, choroLegend } from "../featured/choro-domain";
import { buildThumbFixture, serializeThumbFixture } from "../featured/thumb-build";
import fixtureText from "../featured/thumb-fixture.json?raw";
import type { ThumbFixture } from "../featured/thumb-types";
import { THUMB_CODES } from "../featured/thumb-types";
import { paintThumbnail } from "../featured/thumbnails";
import { lastVisibleDay } from "../shared/asof";
import { initialValues } from "../shared/params";

interface Fs {
  writeFileSync(p: string, data: string): void;
}
const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env ?? {};
const committed = JSON.parse(fixtureText) as ThumbFixture;

/** Every draw call of one canvas (a counting / recording 2D stub). */
function record(code: string): string[] {
  const log: string[] = [];
  const canvas = document.createElement("canvas");
  const props: Record<string, unknown> = {};
  const ctx = new Proxy(props, {
    get(_t, prop) {
      if (typeof prop === "symbol") return undefined;
      if (prop in props) return props[prop];
      if (prop === "measureText") return (t: string) => ({ width: t.length * 5.6 });
      return (...args: unknown[]) => log.push(`${prop}(${args.map((a) => (typeof a === "number" ? String(Math.round(a * 10) / 10) : String(a))).join(",")})`);
    },
    set(_t, prop, value: unknown) {
      props[String(prop)] = value;
      log.push(`${String(prop)}=${String(value)}`);
      return true;
    },
  });
  canvas.getContext = (() => ctx) as unknown as typeof canvas.getContext;
  expect(paintThumbnail(canvas, code), code).toBe(true);
  return log;
}

describe("Featured thumbnail fixture", () => {
  it("equals the seeded generators' first run of each sample (regenerate with SENTINEL_THUMB_FIXTURE=write)", async () => {
    const built = buildThumbFixture();
    const text = serializeThumbFixture(built);
    if (env["SENTINEL_THUMB_FIXTURE"] === "write") {
      const fsName = "node:fs";
      const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
      const proc = (globalThis as { process?: { cwd(): string } }).process;
      // Run from apps/desktop (the vitest root).
      fs.writeFileSync(`${proc?.cwd() ?? "."}/src/widgets/squant/featured/thumb-fixture.json`, text);
      return;
    }
    // A Windows checkout (core.autocrlf) turns the committed LF into CRLF: compare line content only.
    expect(fixtureText.replace(/\r\n/g, "\n")).toBe(text.replace(/\r\n/g, "\n"));
  });

  it("is small: the fixture stays under the size budget the first paint can afford to parse", () => {
    // 64 KiB of JSON parses in well under a millisecond; the full generator outputs are ~240 KiB of Arrow.
    expect(fixtureText.length).toBeLessThan(64 * 1024);
    expect(Object.keys(committed)).toEqual([...THUMB_CODES]);
  });

  it("uses each app's run as_of (the demo as_of) and shows no date after its last visible day (midnight rule)", () => {
    const last = new Date(lastVisibleDay(Date.parse(DEMO_AS_OF))).toISOString().slice(0, 10);
    for (const code of THUMB_CODES) {
      const t = committed[code];
      const spec = SAMPLE_SPECS.find((s) => s.name === code);
      const asOfParam = spec?.params.find((p) => p.kind === "AsOf");
      const expected = asOfParam?.default_json !== null && asOfParam?.default_json !== undefined ? (JSON.parse(asOfParam.default_json) as string) : DEMO_AS_OF;
      expect(t.asOf, code).toBe(expected === "now" ? DEMO_AS_OF : expected);
      if (t.lastDate !== null) expect(t.lastDate <= last, `${code} last date ${t.lastDate} ≤ ${last}`).toBe(true);
    }
  });

  it("each miniature draws the outputs of the app's main view (the §4.13 layout of its first tab)", () => {
    // The main view of an app is its layout key `NAME|` (outputs without a tab) or, for apps whose
    // outputs all sit in tabs, the first tab.
    const main = (name: string): string[] => {
      const spec = SAMPLE_SPECS.find((s) => s.name === name);
      if (spec === undefined) return [];
      const untabbed = spec.outputs.filter((o) => o.tab === null).map((o) => o.id);
      if (untabbed.length > 0) return untabbed;
      const first = spec.outputs[0]?.tab ?? "";
      return Object.keys(APP_LAYOUTS[`${name}|${first}`]?.areas ?? {});
    };
    expect(main("FSCORE")).toEqual(["final"]);
    expect(main("OSCBT")).toEqual(["kde", "sector_vs_bench"]);
    expect(main("BONDRV")).toEqual(["zmatrix", "pair_spread", "pair_z"]);
    expect(main("EQRV")).toEqual(["members", "history"]);
    expect(main("ECODASH")).toEqual(["map", "series", "table"]);
    expect(main("TECHA")).toEqual(["chart", "signals"]);
    expect(main("EARNMON")).toEqual(["bubble", "reporters", "by_sector"]);
    const title = (name: string, id: string): string => SAMPLE_SPECS.find((s) => s.name === name)?.outputs.find((o) => o.id === id)?.title ?? "";
    // The fixture carries those outputs' titles, so each pane is labelled as in the app.
    expect(committed.FSCORE.title).toBe(title("FSCORE", "final"));
    expect([committed.OSCBT.kdeTitle, committed.OSCBT.barsTitle]).toEqual([title("OSCBT", "kde"), title("OSCBT", "sector_vs_bench")]);
    expect([committed.BONDRV.matrixTitle, committed.BONDRV.spreadTitle, committed.BONDRV.zTitle]).toEqual([title("BONDRV", "zmatrix"), title("BONDRV", "pair_spread"), title("BONDRV", "pair_z")]);
    expect([committed.EQRV.tableTitle, committed.EQRV.historyTitle]).toEqual([title("EQRV", "members"), title("EQRV", "history")]);
    expect([committed.ECODASH.mapTitle, committed.ECODASH.seriesTitle, committed.ECODASH.tableTitle]).toEqual([title("ECODASH", "map"), title("ECODASH", "series"), title("ECODASH", "table")]);
    expect(committed.TECHA.title).toBe(title("TECHA", "chart"));
    expect([committed.EARNMON.pendingTitle, committed.EARNMON.tableTitle, committed.EARNMON.barsTitle]).toEqual([title("EARNMON", "bubble"), title("EARNMON", "reporters"), title("EARNMON", "by_sector")]);
    // And the painters label every pane with them.
    const labelled = (code: string, titles: readonly string[]): void => {
      const log = record(`.${code}`);
      for (const t of titles) expect(log.some((l) => l.startsWith(`fillText(${t.toUpperCase().slice(0, 12)}`)), `${code}: ${t}`).toBe(true);
    };
    labelled("FSCORE", [committed.FSCORE.title]);
    labelled("OSCBT", [committed.OSCBT.kdeTitle, committed.OSCBT.barsTitle]);
    labelled("BONDRV", [committed.BONDRV.matrixTitle, committed.BONDRV.spreadTitle, committed.BONDRV.zTitle]);
    labelled("EQRV", [committed.EQRV.tableTitle, committed.EQRV.historyTitle]);
    labelled("ECODASH", [committed.ECODASH.mapTitle, committed.ECODASH.seriesTitle, committed.ECODASH.tableTitle]);
    labelled("TECHA", [committed.TECHA.title]);
    labelled("EARNMON", [committed.EARNMON.pendingTitle, committed.EARNMON.tableTitle, committed.EARNMON.barsTitle]);
  });

  it(".OSCBT shows the sector bars of its main view (not an equity curve) and clips every pane", () => {
    const log = record(".OSCBT");
    const o = committed.OSCBT;
    expect(o.bars.categories.length).toBeGreaterThan(0);
    // One bar per (sector, measure): fillRect calls inside the bars pane.
    const bars = o.bars.series.length * o.bars.categories.length;
    expect(log.filter((l) => l.startsWith("fillRect(")).length).toBeGreaterThanOrEqual(bars);
    expect(log.some((l) => /equity curve|strategy/i.test(l))).toBe(false);
    // Each pane and its plot are clipped (rect + clip pairs).
    expect(log.filter((l) => l === "clip()").length).toBeGreaterThanOrEqual(4);
    // The density is drawn only over the app's view range.
    expect(o.kde.x[0] ?? 0).toBeGreaterThanOrEqual((o.kde.view[0] ?? 0) - Math.abs((o.kde.view[1] ?? 0) - (o.kde.view[0] ?? 0)));
  });

  it(".EQRV draws the app's output (members table + metric history), not a free-form chart", () => {
    const log = record(".EQRV");
    for (const c of committed.EQRV.table.cols) expect(log.some((l) => l.startsWith(`fillText(${c.label.toUpperCase().slice(0, 4)}`)), c.label).toBe(true);
    const first = committed.EQRV.table.rows[0]?.cells[0] ?? "";
    expect(log.some((l) => l.startsWith(`fillText(${first.slice(0, 6)}`))).toBe(true);
    expect(log.some((l) => l.startsWith("arc("))).toBe(false);
  });

  it(".ECODASH colours and labels the map with the Choropleth renderer's domain: the same scale-bar labels as the app", () => {
    const m = committed.ECODASH.map;
    const values = m.values.map((v) => (v === null ? Number.NaN : v));
    const lg = choroLegend(choroDomain(values, m.diverging, m.mid));
    const thumbTexts = record(".ECODASH").filter((l) => l.startsWith("fillText(")).map((l) => l.slice(9, l.indexOf(",")));
    const scaleBar = [`${lg.loPrefix}${lg.lo}`, `${lg.midValue}`, `${lg.hiPrefix}${lg.hi}`];
    expect(scaleBar).toHaveLength(3);

    // The app's renderer, fed the generator's real map output, draws its scale bar: capture its texts.
    const app = findDemoApp("ECODASH");
    const run = app?.generate(initialValues(ECODASH_SPEC), { seed: DEMO_BASE_SEED + (app?.appIndex ?? 0), asOf: committed.ECODASH.asOf });
    const arrow = run?.outputs.find((o) => o.id === "map")?.arrow;
    expect(arrow).toBeDefined();
    const appTexts = renderedTexts(arrow as ArrayBuffer);
    // Scale-bar labels: the end and middle values with their "≤"/"≥" marks and the unit.
    const isScale = (t: string): boolean => /^(≤ |≥ )?−?[\d,]+\.\d+%$/.test(t);
    const appScale = appTexts.filter(isScale);
    expect(appScale.length).toBeGreaterThanOrEqual(3);
    for (const t of appScale.slice(-3)) expect(thumbTexts, `thumbnail draws the app's scale label ${t}`).toContain(t);
  });
});

/** Every fillText string of one CHOROPLETH_RENDERER paint (stubbed context, size and frames). */
function renderedTexts(arrow: ArrayBuffer): string[] {
  const texts: string[] = [];
  const restore: (() => void)[] = [];
  const proto = HTMLCanvasElement.prototype as unknown as { getContext: unknown };
  const origCtx = proto.getContext;
  proto.getContext = function getContext() {
    const target: Record<string, unknown> = {
      measureText: (t: string) => ({ width: t.length * 6 }),
      createLinearGradient: () => ({ addColorStop: () => undefined }),
      fillText: (t: unknown) => texts.push(String(t)),
    };
    return new Proxy(target, {
      get: (t, prop: string) => (prop in t ? t[prop] : () => undefined),
      set: (t, prop: string, v) => {
        t[prop] = v;
        return true;
      },
    });
  };
  restore.push(() => (proto.getContext = origCtx));
  for (const [prop, v] of [
    ["clientWidth", 720],
    ["clientHeight", 360],
  ] as const) {
    const desc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, prop);
    Object.defineProperty(HTMLElement.prototype, prop, { configurable: true, get: () => v });
    restore.push(() => {
      if (desc !== undefined) Object.defineProperty(HTMLElement.prototype, prop, desc);
    });
  }
  const g = globalThis as unknown as Record<string, unknown>;
  const frames: FrameRequestCallback[] = [];
  const raf = g["requestAnimationFrame"];
  const caf = g["cancelAnimationFrame"];
  const ro = g["ResizeObserver"];
  const observers: (() => void)[] = [];
  g["requestAnimationFrame"] = (cb: FrameRequestCallback) => frames.push(cb);
  g["cancelAnimationFrame"] = () => undefined;
  g["ResizeObserver"] = class {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(): void {
      observers.push(() => this.cb([], this as unknown as ResizeObserver));
    }
    unobserve(): void {}
    disconnect(): void {}
  };
  restore.push(() => {
    g["requestAnimationFrame"] = raf;
    g["cancelAnimationFrame"] = caf;
    g["ResizeObserver"] = ro;
  });
  try {
    const box = document.createElement("div");
    document.body.append(box);
    const h = CHOROPLETH_RENDERER.render(box, arrow, {}, undefined);
    for (const o of observers) o();
    for (let k = 0; k < 4 && frames.length > 0; k += 1) for (const cb of frames.splice(0)) cb(0);
    h.dispose();
    box.remove();
  } finally {
    for (const r of restore.reverse()) r();
  }
  return texts;
}
