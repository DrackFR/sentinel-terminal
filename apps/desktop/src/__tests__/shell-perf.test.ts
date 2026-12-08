// @vitest-environment jsdom
// SPEC-0020 §5 performance budgets (jsdom proxies: they bound algorithmic and DOM-write cost, not
// WebView frames). Measured values are embedded in the test names so the reporter prints them.
import { describe, expect, it } from "vitest";
import { didYouMean, suggest } from "../command-bar/search";
import { type Rect, placeRect } from "../shell/geometry";
import { GestureController } from "../shell/interaction";
import type { LaunchpadView } from "../shell/LaunchpadView";
import { createMemoryPersistence, validateWorkspace } from "../shell/persistence";
import { type PageModel, WorkspaceModel } from "../shell/workspace";
import { makeShell } from "./ui-helpers";

function percentile(samples: number[], p: number): number {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * p) - 1)] as number;
}
const fmt = (n: number): string => n.toFixed(3);
function sample(n: number, fn: (i: number) => void, warm = Math.min(100, n)): number[] {
  for (let i = 0; i < warm; i += 1) fn(i);
  const out: number[] = [];
  for (let i = 0; i < n; i += 1) {
    const t0 = performance.now();
    fn(i);
    out.push(performance.now() - t0);
  }
  return out;
}

const CANVAS = { width: 1920, height: 1000 };
const LINES = ["MOST", "WEI", "TOP", "MECO", "N", "ECAL", "AAPL G", "MSFT DES", "NVDA FA", "PETR4 HDS", "SPY QM", "BTC PERP HYPE"];
const spec = (i: number) => ({ commandCode: "DES", invokedCode: "DES", title: "Security description", symbol: `S${i}`, freshness: { code: "A" as const, sourceProvider: "mock", updatedAtUtc: "2026-12-07T15:45:00Z" } });

function fillPage(page: PageModel, n = 12): void {
  for (let i = 0; i < n; i += 1) page.layout.openPanel(spec(i));
}

// --- panel drag frame: 12 panels, 1,000 pointermove -> rAF flush cycles on one panel ---------------
const dragWs = new WorkspaceModel({ persistence: createMemoryPersistence(), autosave: false, canvas: () => CANVAS });
const dragLayout = dragWs.activePage.layout;
dragLayout.setCanvas(CANVAS);
fillPage(dragWs.activePage);
const els = new Map<string, HTMLElement>(dragLayout.panels.map((p) => [p.id, document.createElement("div")]));
const ghost = document.createElement("div");
let pending: FrameRequestCallback | undefined;
const gc = new GestureController(
  dragLayout,
  {
    elementOf: (id) => els.get(id),
    zoom: () => 1,
    canvasPoint: (x, y) => ({ x, y }),
    preview: (r: Rect | null) => {
      ghost.hidden = r === null;
      if (r !== null) ghost.style.setProperty("left", `${r.x}px`);
    },
  },
  (cb) => {
    pending = cb;
    return 1;
  },
);
const target = dragLayout.panels[5]!.id;
const cycle = (i: number): void => {
  gc.move(600 + (i % 400), 400 + ((i * 7) % 300));
  const cb = pending;
  pending = undefined;
  cb?.(0);
};
gc.begin(target, "move", 600, 400);
const dragMove = sample(500, cycle);
gc.cancel();
gc.begin(target, "se", 600, 400);
const dragResize = sample(500, cycle);
gc.cancel();
const dragP95 = percentile([...dragMove, ...dragResize], 0.95);

// --- placement: placeRect with 11 panels ------------------------------------------------------------
const eleven = dragLayout.panels.slice(0, 11).map((p) => p.rect);
const placeP95 = percentile(
  sample(1000, () => placeRect(eleven, CANVAS)),
  0.95,
);
dragWs.destroy();

// --- focus and keyboard move/resize reflow through the shell (12 panels, rendered) ------------------
const h = makeShell("16:9", { measureHost: () => CANVAS });
for (const line of LINES) h.open(line);
const panelCount = h.shell.layout.panels.length;
const focusP95 = percentile(
  sample(2000, () => h.shell.layout.cycleFocus(1), 200),
  0.95,
);
const first = h.shell.layout.panels[0]!.id;
const reflowP95 = percentile(
  sample(1000, (i) => {
    if (i % 2 === 0) h.shell.layout.movePanel(first, i % 4 === 0 ? "right" : "left");
    else h.shell.layout.resizePanel(first, i % 4 === 1 ? "right" : "left");
  }),
  0.95,
);

// --- tab switch: 2 tabs x 12 panels hydrated; then 20 switches into a dehydrated tab -----------------
h.key({ key: "t", ctrlKey: true });
for (const line of LINES) h.open(line);
const [ta, tb] = h.shell.tabs.tabs.map((t) => t.id);
const switchP95 = percentile(
  sample(200, (i) => h.shell.tabs.activateTab(i % 2 === 0 ? ta! : tb!), 20),
  0.95,
);
// Two more 12-panel tabs exceed MAX_MOUNTED_PANELS (36): round-robin always enters the LRU page,
// which the mount cap has just dehydrated.
for (let k = 0; k < 2; k += 1) {
  h.key({ key: "t", ctrlKey: true });
  for (const line of LINES) h.open(line);
}
const views = (h.shell as unknown as { views: Map<string, LaunchpadView> }).views;
const ids = h.shell.tabs.tabs.map((t) => t.id);
for (const id of ids) h.shell.tabs.activateTab(id);
let enteredDehydrated = 0;
const coldSamples: number[] = [];
for (let i = 0; i < 20; i += 1) {
  const id = ids[i % ids.length]!;
  const page = h.shell.tabs.tabs.find((t) => t.id === id)!.pages[0]!;
  if (views.get(page.id)?.isHydrated === false) enteredDehydrated += 1;
  const t0 = performance.now();
  h.shell.tabs.activateTab(id);
  coldSamples.push(performance.now() - t0);
}
const coldP95 = percentile(coldSamples, 0.95);
h.destroy();

// --- persist / restore: 16 tabs x 2 pages x 12 panels + 64 screens -------------------------------------
const big = new WorkspaceModel({ persistence: createMemoryPersistence(), autosave: false, canvas: () => CANVAS });
for (let t = 0; t < 16; t += 1) {
  if (t > 0) big.newTab();
  fillPage(big.activePage);
  big.addPage();
  fillPage(big.activePage);
}
for (let s = 0; s < 64; s += 1) big.saveScreen(`Screen ${s}`);
const KEY = "sentinel.workspace.perf";
const persistP95 = percentile(
  sample(200, () => {
    const v = validateWorkspace(big.toPersisted());
    localStorage.setItem(KEY, JSON.stringify(v));
  }, 20),
  0.95,
);
const fixture = big.toPersisted();
const fixtureShape = `${fixture.tabs.length}x${fixture.tabs[0]!.pages.length}x${fixture.tabs[0]!.pages[0]!.panels.length}+${fixture.screens.length}`;
const bytes = localStorage.getItem(KEY)!.length;
big.destroy();
const restoreP95 = percentile(
  sample(100, () => {
    const raw = localStorage.getItem(KEY)!;
    const v = validateWorkspace(JSON.parse(raw));
    const ws = new WorkspaceModel({ persistence: createMemoryPersistence(v), autosave: false, canvas: () => CANVAS });
    ws.destroy();
  }, 10),
  0.95,
);
localStorage.removeItem(KEY);

// --- palette with the A1 ranking ----------------------------------------------------------------------
const recentLines = ["AAPL DES", "MSFT G", "PETR4 HDS", "EURUSD CUR FX", "NVDA FA", "SPY QM", "WEI", "MOST"];
const typed = ["AAPL EQ DES 5Y", "fomc", "petr4 b3 eq g", "vault", "heatmap", "jupyter", "BTC PERP HYPE", "?why did nvda gap", "sm", "x", "q", "EURUSD CUR FX"];
const keystrokes = typed.flatMap((t) => Array.from({ length: t.length }, (_, i) => t.slice(0, i + 1)));
const suggestP95 = percentile(
  sample(keystrokes.length * 50, (i) => suggest(keystrokes[i % keystrokes.length]!, 12, { recentLines })),
  0.95,
);
const failing = ["AAPL DESS", "AAPL EQ DESS", "AAPL TAPS 5D", "EURUSD TAPS", "HLEP", "KALSI", "AAPL GIPP", "AAPL WEII", "AAPL FAA"];
const dymP95 = percentile(
  sample(failing.length * 100, (i) => didYouMean(failing[i % failing.length]!)),
  0.95,
);

describe("SPEC-0020 §5 budgets (jsdom proxy)", () => {
  it(`panel drag frame (12 panels, 1,000 move->rAF cycles incl. snap, dock zone, style writes): p95=${fmt(dragP95)} ms (budget < 16.67 ms)`, () => {
    expect(dragMove).toHaveLength(500);
    expect(dragResize).toHaveLength(500);
    expect(dragP95).toBeLessThan(16.67);
  });

  it(`placement (placeRect, 11 panels on 1920x1000, 1,000 runs): p95=${fmt(placeP95)} ms (budget < 1 ms)`, () => {
    expect(placeP95).toBeLessThan(1);
  });

  it(`focus / z-order switch across ${panelCount} panels: p95=${fmt(focusP95)} ms over 2,000 (budget < 8.33 ms)`, () => {
    expect(panelCount).toBe(12);
    expect(focusP95).toBeLessThan(8.33);
  });

  it(`keyboard move/resize reflow, ${panelCount} panels: p95=${fmt(reflowP95)} ms over 1,000 ops (budget < 8.33 ms)`, () => {
    expect(reflowP95).toBeLessThan(8.33);
  });

  it(`tab switch 2x12 hydrated: p95=${fmt(switchP95)} ms over 200; into a dehydrated tab: p95=${fmt(coldP95)} ms over 20 (${enteredDehydrated} dehydrated) (budget < 50 ms both)`, () => {
    expect(enteredDehydrated).toBeGreaterThanOrEqual(16);
    expect(switchP95).toBeLessThan(50);
    expect(coldP95).toBeLessThan(50);
  });

  it(`layout persist ${fixtureShape} (${bytes} chars): p95=${fmt(persistP95)} ms (budget < 5 ms)`, () => {
    expect(fixtureShape).toBe("16x2x12+64");
    expect(persistP95).toBeLessThan(5);
  });

  it(`workspace restore (getItem + parse + validate + model build): p95=${fmt(restoreP95)} ms (budget < 20 ms)`, () => {
    expect(restoreP95).toBeLessThan(20);
  });

  it(`palette with A1 ranking + 8 recent lines: suggest p95=${fmt(suggestP95)} ms (budget < 8 ms); didYouMean p95=${fmt(dymP95)} ms (budget < 1 ms)`, () => {
    expect(suggestP95).toBeLessThan(8);
    expect(dymP95).toBeLessThan(1);
  });
});
