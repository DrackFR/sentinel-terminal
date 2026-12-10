// @vitest-environment jsdom
// Performance budgets (SPEC-0005 section 5). NOTE: these are jsdom/Node proxies,
// not WebView frame measurements; they bound algorithmic cost only. Measured
// values are embedded in the test names so the reporter prints them.
import { describe, expect, it } from "vitest";
import { COMMANDS } from "../command-bar/catalog";
import { suggest } from "../command-bar/search";
import { MOCK_SYMBOLS } from "../command-bar/symbols";
import { makeShell } from "./ui-helpers";

function percentile(samples: number[], p: number): number {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * p) - 1)] as number;
}

const fmt = (n: number): string => n.toFixed(3);

// --- fuzzy search: every keystroke of realistic inputs over 219 commands + 1,000 symbols
const typed = ["AAPL EQ DES 5Y", "fomc", "petr4 b3 eq g", "vault", "heatmap", "jupyter", "BTC PERP HYPE", "?why did nvda gap", "sm", "x", "q", "EURUSD CUR FX"];
const keystrokes: string[] = typed.flatMap((t) => Array.from({ length: t.length }, (_, i) => t.slice(0, i + 1)));
const ROUNDS = 100;
for (let r = 0; r < 20; r += 1) for (const k of keystrokes) suggest(k); // warm-up
const searchSamples: number[] = [];
for (let r = 0; r < ROUNDS; r += 1) {
  for (const k of keystrokes) {
    const t0 = performance.now();
    suggest(k);
    searchSamples.push(performance.now() - t0);
  }
}
const searchP95 = percentile(searchSamples, 0.95);
const searchMax = Math.max(...searchSamples);

// --- reflow / focus switch across 12 panels
const h = makeShell("32:9");
for (const line of ["MOST", "WEI", "TOP", "MECO", "N", "ECAL", "AAPL G", "MSFT DES", "NVDA FA", "PETR4 HDS", "SPY QM", "BTC PERP HYPE"]) {
  h.open(line);
}
const panelCount = h.shell.layout.panels.length;
for (let i = 0; i < 200; i += 1) h.shell.layout.cycleFocus(1); // warm-up
const focusSamples: number[] = [];
for (let i = 0; i < 2000; i += 1) {
  const t0 = performance.now();
  h.shell.layout.cycleFocus(1); // notifies -> shell.render() reconciles all 12 panels
  focusSamples.push(performance.now() - t0);
}
const reflowSamples: number[] = [];
const first = h.shell.layout.panels[0]!;
for (let i = 0; i < 1000; i += 1) {
  const t0 = performance.now();
  h.shell.layout.movePanel(first.id, i % 2 === 0 ? "right" : "left"); // swaps two rects -> style writes
  reflowSamples.push(performance.now() - t0);
}
const focusP95 = percentile(focusSamples, 0.95);
const reflowP95 = percentile(reflowSamples, 0.95);

describe("performance budgets (jsdom proxy)", () => {
  it(`fuzzy search over ${COMMANDS.length} commands + ${MOCK_SYMBOLS.length} symbols: p95=${fmt(searchP95)} ms max=${fmt(searchMax)} ms over ${searchSamples.length} keystrokes (budget p95 < 8 ms)`, () => {
    expect(COMMANDS).toHaveLength(219);
    expect(MOCK_SYMBOLS).toHaveLength(1000);
    expect(searchP95).toBeLessThan(8);
  });

  it(`focus switch across ${panelCount} panels: p95=${fmt(focusP95)} ms over ${focusSamples.length} switches (budget < 8.33 ms)`, () => {
    expect(panelCount).toBe(12);
    expect(focusP95).toBeLessThan(8.33);
  });

  it(`tiling reflow (move/swap) across ${panelCount} panels: p95=${fmt(reflowP95)} ms over ${reflowSamples.length} reflows (budget < 8.33 ms)`, () => {
    expect(reflowP95).toBeLessThan(8.33);
    h.destroy();
  });
});
