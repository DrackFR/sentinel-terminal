// @vitest-environment jsdom
// On-demand timing proxies (SPEC-0016 §5, A1.1 P-6; regression tripwires, never the number of
// record — that is measured on the built app over CDP). Skipped unless SENTINEL_PERF=1:
//   SENTINEL_PERF=1 npx vitest run --pool=forks --no-file-parallelism --maxWorkers=1 src/widgets/squant/__tests__/perf/studio.perf.test.ts
// Budgets unchanged: QNT open 150 ms, function-tab switch 50 ms, SQQ Reference search 16 ms per
// keystroke, SQQ Builder re-emit 16 ms per edit. Each value is the median of PERF_RUNS runs; QNT open
// is a cold open (fresh module instance per mount, the module loaded before the clock starts). The
// default suite asserts the deterministic work bounds instead (qnt, sqq-reference, sqq-builder tests).
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SquantClient } from "../../shared/squant-client";
import type { SqqEnv } from "../../sqq/api";
import { demoPicked, fakeHost, loadAppServices, mountCtx, until } from "../helpers";
import { PERF_ENABLED, PERF_RUNS, report } from "./perf-gate";

const QNT_OPEN_BUDGET_MS = 150;
const TAB_SWITCH_BUDGET_MS = 50;
const REFERENCE_SEARCH_BUDGET_MS = 16;
const BUILDER_REEMIT_BUDGET_MS = 16;
const AS_OF = "2026-12-07T21:00:00Z";

afterEach(() => document.body.replaceChildren());

function sqqEnv(client: SquantClient): SqqEnv {
  return { client, demo: true, projectId: () => "01JF8Z6N4QDEM0PR0JECT00001", defaultAsOf: () => AS_OF, openInBuilder: () => undefined, openReference: () => undefined };
}

describe.skipIf(!PERF_ENABLED)("perf proxy: Studio and SQQ panels (jsdom)", () => {
  it(`QNT open (cold, project list rendered): median of ${PERF_RUNS} < ${QNT_OPEN_BUDGET_MS} ms`, async () => {
    const samples: number[] = [];
    for (let i = 0; i < PERF_RUNS; i += 1) {
      vi.resetModules();
      const { mountQnt } = await import("../../studio/qnt");
      const { adaptShell } = await import("../../shared/host");
      // The fresh module graph has its own UI kit instance (no panel host registered): QNT draws its own tab row.
      const box = document.createElement("div");
      document.body.append(box);
      const t0 = performance.now();
      const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), loadApps: loadAppServices });
      await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
      samples.push(performance.now() - t0);
      m.unmount();
      box.remove();
    }
    expect(report("QNT open (cold)", samples, QNT_OPEN_BUDGET_MS).verdict).not.toBe("fail");
  });

  it(`function-tab switch to a mounted tab: median of ${PERF_RUNS} < ${TAB_SWITCH_BUDGET_MS} ms`, async () => {
    const { mountQnt } = await import("../../studio/qnt");
    const { adaptShell } = await import("../../shared/host");
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    const order = ["help", "featured", "studio"];
    const samples: number[] = [];
    for (let i = 0; i < PERF_RUNS; i += 1) {
      const id = order[i % order.length] as string;
      const t0 = performance.now();
      h.select(id);
      samples.push(performance.now() - t0);
    }
    expect(report("QNT tab switch", samples, TAB_SWITCH_BUDGET_MS).verdict).not.toBe("fail");
    m.unmount();
    h.unregister();
  });

  it(`SQQ Reference search per keystroke: median of ${PERF_RUNS} < ${REFERENCE_SEARCH_BUDGET_MS} ms`, async () => {
    const { mountSqqReference } = await import("../../sqq/reference");
    const { createDemoSquantClient } = await import("../../demo/client");
    const host = document.createElement("div");
    document.body.append(host);
    const r = mountSqqReference(host, sqqEnv(createDemoSquantClient({ stepMs: 0 })));
    await until(() => host.querySelector(".sqqr__list .ui-table") !== null);
    // Each sample: one keystroke sequence step on the full registry (index query + list re-render).
    const words = ["ts.avg", "zscore by sector", "known_at", "volatility", "a", "rolling", "market cap"];
    const samples: number[] = [];
    for (let i = 0; i < PERF_RUNS; i += 1) {
      const w = words[i % words.length] as string;
      const t0 = performance.now();
      for (let k = 1; k <= w.length; k += 1) r.search(w.slice(0, k));
      samples.push((performance.now() - t0) / w.length);
    }
    expect(report("SQQ Reference search (per keystroke)", samples, REFERENCE_SEARCH_BUDGET_MS).verdict).not.toBe("fail");
    r.unmount();
  });

  it(`SQQ Builder re-emit per edit: median of ${PERF_RUNS} < ${BUILDER_REEMIT_BUDGET_MS} ms`, async () => {
    const { mountSqqBuilder } = await import("../../sqq/builder");
    const { createDemoSquantClient } = await import("../../demo/client");
    const host = document.createElement("div");
    document.body.append(host);
    const b = mountSqqBuilder(host, sqqEnv(createDemoSquantClient({ stepMs: 0 })));
    await until(() => host.querySelector(".sqqb-card") !== null);
    b.load(`universe members("IDX:DEMO50") | select c = px.close, z = xs.zscore(qual.roe, by = ref.sector) | as_of ${AS_OF} adjust raw`);
    const input = [...host.querySelectorAll<HTMLInputElement>("[aria-label]")].find((x) => x.getAttribute("aria-label") === "Expression 1") as HTMLInputElement;
    const samples: number[] = [];
    for (let i = 0; i < PERF_RUNS; i += 1) {
      const v = `ts.avg(px.close, ${i + 2}B)`;
      const t0 = performance.now();
      input.value = v;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      samples.push(performance.now() - t0);
      expect(b.text()).toContain(v);
    }
    expect(report("SQQ Builder re-emit (per edit)", samples, BUILDER_REEMIT_BUDGET_MS).verdict).not.toBe("fail");
    b.unmount();
  });
});
