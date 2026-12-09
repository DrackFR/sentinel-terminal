// @vitest-environment jsdom
// On-demand timing proxy (SPEC-0016 A1.1 P-6; never the number of record — that is the built app
// over CDP): Featured gallery first paint incl. 7 thumbnails, budget 150 ms (§5), median of
// PERF_RUNS fresh-module mounts (`vi.resetModules()` + dynamic import: featured, thumbnail, fixture
// and UI-kit modules re-evaluated with empty caches). Skipped unless SENTINEL_PERF=1:
//   SENTINEL_PERF=1 npx vitest run --pool=forks --no-file-parallelism --maxWorkers=1 src/widgets/squant/__tests__/perf/featured.perf.test.ts
// The default suite asserts the deterministic work bounds instead (`featured.test.ts`).
import { afterAll, describe, expect, it, vi } from "vitest";
import type { SquantTabEnv } from "../../shared/env";
import { demoPicked, loadAppServices, testShell } from "../helpers";
import { PERF_ENABLED, PERF_RUNS, report } from "./perf-gate";

/** §5: Featured gallery first paint incl. 7 thumbnails (ms). */
const FEATURED_FIRST_PAINT_BUDGET_MS = 150;

const origGetContext = HTMLCanvasElement.prototype.getContext;
afterAll(() => {
  HTMLCanvasElement.prototype.getContext = origGetContext;
});

function env(): SquantTabEnv {
  return {
    client: demoPicked().client,
    demo: true,
    shell: testShell(),
    loadApps: loadAppServices,
    panelId: "perf",
    showTab: () => undefined,
    openInStudio: () => undefined,
    openSqqBuilder: () => undefined,
    openHelp: () => undefined,
    openCommand: () => undefined,
  };
}

/** One fresh-module mount: ms from mount to the cards in the DOM, and to all 7 thumbnails painted. */
async function freshMount(): Promise<{ cards: number; thumbs: number; painted: number }> {
  vi.resetModules();
  const fresh = await import("../../featured/featured");
  // A no-op 2D context (jsdom has none; real canvases do not record calls).
  const noop = (): void => undefined;
  HTMLCanvasElement.prototype.getContext = function getContext() {
    const props: Record<string, unknown> = {};
    return new Proxy(props, {
      get: (_t, k) => (typeof k === "string" && k in props ? props[k] : k === "measureText" ? (t: string) => ({ width: t.length * 5.6 }) : noop),
      set: (_t, k, v: unknown) => {
        props[String(k)] = v;
        return true;
      },
    });
  } as unknown as typeof HTMLCanvasElement.prototype.getContext;
  const box = document.createElement("div");
  document.body.append(box);
  const t0 = performance.now();
  const m = fresh.mountFeatured(box, env());
  const cards = performance.now() - t0;
  await m.thumbnails;
  const thumbs = performance.now() - t0;
  const painted = box.querySelectorAll('.sq-fcard canvas[data-state="painted"]').length;
  m.unmount();
  box.remove();
  return { cards, thumbs, painted };
}

describe.skipIf(!PERF_ENABLED)("perf proxy: Featured gallery first paint", () => {
  it(`incl. 7 thumbnails: median of ${PERF_RUNS} fresh-module mounts < ${FEATURED_FIRST_PAINT_BUDGET_MS} ms`, { timeout: 60_000 }, async () => {
    const samples: { cards: number; thumbs: number; painted: number }[] = [];
    for (let i = 0; i < PERF_RUNS; i += 1) samples.push(await freshMount());
    for (const s of samples) expect(s.painted).toBe(7);
    report("featured cards in DOM (synchronous mount)", samples.map((s) => s.cards), FEATURED_FIRST_PAINT_BUDGET_MS);
    const r = report("featured first paint incl. 7 thumbnails", samples.map((s) => s.thumbs), FEATURED_FIRST_PAINT_BUDGET_MS);
    expect(r.verdict).not.toBe("fail");
  });
});
