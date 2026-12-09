// @vitest-environment jsdom
// On-demand timing proxy (SPEC-0016 §5 / A1.1 P-6): first paint of the Canvas renderers, skipped
// unless SENTINEL_PERF=1. The number of record is measured on the built app over CDP; this jsdom
// proxy is a regression tripwire only. Each sample is a COLD mount: a fresh module instance (so
// the Choropleth includes its one-time world-outline decode), median of PERF_RUNS, budgets
// unchanged (Bar / Line / Radar 30 ms, Choropleth incl. decode 60 ms), benchmark tolerance.
//   SENTINEL_PERF=1 npx vitest run --pool=forks --no-file-parallelism --maxWorkers=1 src/widgets/squant/__tests__/perf/renderers.perf.test.ts
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { OutputRenderer } from "../../apps/contracts";
import { buildArrow, f64, utf8 } from "../../demo/arrow";
import { installRendererEnv } from "../renderer-env";
import { PERF_ENABLED, PERF_RUNS, report } from "./perf-gate";

const BUDGET_MS: Readonly<Record<string, number>> = { Bar: 30, Line: 30, Radar: 30, Choropleth: 60 };

const meta = { asOf: "2026-12-07T21:00:00Z", queryHash: "perf" };
const FIXTURES: Readonly<Record<string, () => ArrayBuffer>> = {
  Bar: () =>
    buildArrow(
      { category: utf8(["Sector A", "Sector B", "Sector C", "Sector D", "Sector E", "Sector F"]), total: f64([0.12, -0.05, 0.3, 0.02, 0.08, -0.11]), max: f64([0.4, 0.1, 0.5, 0.2, 0.3, 0.05]) },
      { ...meta, render: { format: "pct", series: [{ column: "total", label: "Total" }, { column: "max", label: "Max" }], guides: [{ value: 0.08, label: "Benchmark" }] } },
    ),
  Line: () => {
    const x = Array.from({ length: 241 }, (_, i) => -0.6 + i / 200);
    return buildArrow(
      { x: f64(x), a: f64(x.map((v) => Math.exp(-((v - 0.1) ** 2) / 0.02))), b: f64(x.map((v) => Math.exp(-((v + 0.1) ** 2) / 0.01))), c: f64(x.map((v) => Math.exp(-((v - 0.3) ** 2) / 0.03))) },
      { ...meta, render: { xFormat: "pct", series: [{ column: "a", label: "Total", fill: true }, { column: "b", label: "Min" }, { column: "c", label: "Max", dash: "dashed" }] } },
    );
  },
  Radar: () => buildArrow({ axis: utf8(["Value", "Quality", "Momentum", "Growth", "Size"]), security: f64([80, 55, 62, 40, 70]), peers: f64([50, 50, 48, 52, 55]) }, { ...meta, render: { min: 0, max: 100 } }),
  Choropleth: () =>
    buildArrow(
      { iso3: utf8(["BRA", "USA", "DEU", "IND", "ZAF", "CHN", "FRA", "AUS"]), value: f64([4.6, 2.9, 2.3, 3.6, 4.5, 0.4, 1.8, 2.8]), label: utf8(["Brazil", "United States", "Germany", "India", "South Africa", "China", "France", "Australia"]) },
      { ...meta, render: { scale: "sequential", unit: "%" } },
    ),
};

/** The renderer of `kind` from a FRESH module instance (no warm caches). */
async function coldRenderer(kind: string): Promise<OutputRenderer> {
  vi.resetModules();
  const mod = (await import("../../apps/renderers/index")) as { PACK_RENDERERS: readonly OutputRenderer[] };
  const r = mod.PACK_RENDERERS.find((x) => x.kind === kind);
  if (r === undefined) throw new Error(kind);
  return r;
}

describe.skipIf(!PERF_ENABLED)("renderer first paint (jsdom proxy, SENTINEL_PERF=1)", () => {
  let restore = (): void => undefined;
  beforeAll(() => {
    restore = installRendererEnv();
  });
  afterAll(() => restore());
  for (const kind of Object.keys(BUDGET_MS)) {
    it(`${kind} first paint ≤ ${BUDGET_MS[kind]} ms (median of ${PERF_RUNS} cold mounts)`, async () => {
      const samples: number[] = [];
      for (let i = 0; i < PERF_RUNS; i += 1) {
        const renderer = await coldRenderer(kind);
        const arrow = (FIXTURES[kind] as () => ArrayBuffer)();
        const box = document.createElement("div");
        document.body.append(box);
        const t0 = performance.now();
        const h = renderer.render(box, arrow, {});
        samples.push(performance.now() - t0);
        h.dispose();
        box.remove();
      }
      const r = report(`${kind} first paint${kind === "Choropleth" ? " incl. outline decode" : ""}`, samples, BUDGET_MS[kind] ?? 30);
      expect(r.verdict).not.toBe("fail");
    });
  }
});
