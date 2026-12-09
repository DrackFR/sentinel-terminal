// @vitest-environment jsdom
// On-demand timing proxy (SPEC-0016 A1.1 P-6; never the number of record): the safe markdown
// renderer on each hostile input of `markdown-hostile.ts`, block and inline render together, median
// of PERF_RUNS runs against the former 100 ms per-case tripwire. Skipped unless SENTINEL_PERF=1:
//   SENTINEL_PERF=1 npx vitest run --pool=forks --no-file-parallelism --maxWorkers=1 src/widgets/squant/__tests__/perf/markdown.perf.test.ts
// The default suite asserts the deterministic work bounds instead (`markdown-bounds.test.ts`).
import { describe, expect, it } from "vitest";
import { markdownElement, renderInlineMarkdown } from "../../shared/markdown";
import { HOSTILE_MARKDOWN } from "../markdown-hostile";
import { PERF_ENABLED, PERF_RUNS, report } from "./perf-gate";

/** Per-case tripwire (ms): block + inline render of one hostile input. */
const HOSTILE_BUDGET_MS = 100;

describe.skipIf(!PERF_ENABLED)("perf proxy: markdown renderer on hostile input", () => {
  for (const [name, md] of HOSTILE_MARKDOWN) {
    it(`${name}: median of ${PERF_RUNS} < ${HOSTILE_BUDGET_MS} ms`, () => {
      // One warm-up run (module JIT), then the measured runs.
      markdownElement(md);
      const samples: number[] = [];
      for (let i = 0; i < PERF_RUNS; i += 1) {
        const t0 = performance.now();
        markdownElement(md);
        renderInlineMarkdown(md);
        samples.push(performance.now() - t0);
      }
      const r = report(`markdown hostile ${name}`, samples, HOSTILE_BUDGET_MS);
      expect(r.verdict).not.toBe("fail");
    });
  }
});
