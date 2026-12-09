// Review B2: every dataset id used by the examples, the function registry and the field catalog is
// a canonical SPEC-0015 §4.3 id that resolves in `catalog.datasets`, and the demo client never
// reports a dataset as available (nothing on the demo path is real data).
import { describe, expect, it } from "vitest";
import { createDemoSquantClient } from "../demo/client";
import { demoDatasets, demoExamples, demoFields, demoFunctions } from "../demo/fixtures";
import type { DatasetInfo } from "../shared/dto";

/** SPEC-0015 §4.3 (amended): the dataset read contract. */
const CANONICAL = ["raw_ohlcv", "corporate_actions", "macro_pit_vintages", "extracted_kpis", "fundamentals_pit", "entity_map", "index_membership_pit", "estimates_pit", "holdings_pit", "peers", "portfolios"];

describe("dataset ids (SPEC-0015 §4.3)", () => {
  it("catalog.datasets lists exactly the canonical ids", () => {
    expect(demoDatasets().map((d) => d.id).sort()).toEqual([...CANONICAL].sort());
  });

  it("every id used by examples, functions and fields resolves in catalog.datasets", () => {
    const known = new Set(demoDatasets().map((d) => d.id));
    const used = [
      ...demoExamples().flatMap((e) => e.datasets.map((d) => `example ${e.id}: ${d.id}`)),
      ...demoFunctions().entries.flatMap((f) => f.datasets.map((d) => `function ${f.name}: ${d}`)),
      ...demoFields().fields.map((f) => `field ${f.id}: ${f.dataset}`),
    ];
    expect(used.filter((u) => !known.has(u.slice(u.lastIndexOf(": ") + 2)))).toEqual([]);
  });

  it("the demo client reports every dataset as demo data only, never available", async () => {
    const c = createDemoSquantClient({ stepMs: 0 });
    const ds = await c.control<DatasetInfo[]>("catalog.datasets", {});
    expect(ds.length).toBe(CANONICAL.length);
    for (const d of ds) {
      expect(d.state).toBe("demo data only");
      expect(d.available).toBe(false);
    }
  });
});
