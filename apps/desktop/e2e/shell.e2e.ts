// First paint (SPEC-0020 §5): navigation start -> performance.mark("sentinel:first-paint"), set in
// the first rAF after the chrome is in the DOM and the fonts are registered; median of 5 cold
// loads of the production build (vite preview) at 1920x1080 in Edge.
import { expect, test } from "@playwright/test";

const LOADS = 5;
const BUDGET_MS = 300;

for (const [label, url] of [
  ["demo launchpad", "/?demo=1"],
  ["empty workspace", "/?demo=1&screen=03"],
] as const) {
  test(`first paint: ${label}`, async ({ browser }) => {
    const samples: number[] = [];
    for (let i = 0; i < LOADS; i += 1) {
      const ctx = await browser.newContext({ viewport: { width: 1920, height: 1080 } });
      const page = await ctx.newPage();
      await page.goto(url);
      const t = await page.waitForFunction(() => {
        const m = performance.getEntriesByName("sentinel:first-paint")[0];
        return m === undefined ? false : m.startTime;
      });
      samples.push(Number(await t.jsonValue()));
      await ctx.close();
    }
    const sorted = [...samples].sort((a, b) => a - b);
    const median = sorted[Math.floor(sorted.length / 2)] ?? Number.POSITIVE_INFINITY;
    console.log(`first-paint ${label}: median ${median.toFixed(1)} ms (samples ${samples.map((s) => s.toFixed(1)).join(", ")}) budget < ${BUDGET_MS} ms`);
    expect(median).toBeLessThan(BUDGET_MS);
  });
}
