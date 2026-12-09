// SPEC-0016 §7 M1 (A1-r1): every sample's DotWidgetSpec passes the SPEC-0009 §4.11 rules (TS port).
import { describe, expect, it } from "vitest";
import type { DotWidgetSpec } from "../apps/contracts";
import { specViolations } from "../apps/spec-validation";
import { SAMPLE_SPECS, VOLARB_SPEC } from "../demo/apps/specs";

describe("DotWidgetSpec validation (SPEC-0009 §4.11 port)", () => {
  it.each([...SAMPLE_SPECS, VOLARB_SPEC].map((s) => [s.name, s] as const))("%s passes", (_n, spec) => {
    expect(specViolations(spec)).toEqual([]);
  });

  it("every select_param of the samples names a declared param", () => {
    for (const s of SAMPLE_SPECS) for (const o of s.outputs) if (o.select_param) expect(s.params.map((p) => p.id)).toContain(o.select_param);
  });

  const base = SAMPLE_SPECS[0] as DotWidgetSpec;
  it.each<[string, DotWidgetSpec, RegExp]>([
    ["bad name", { ...base, name: "fscore" }, /name/],
    ["long run_label", { ...base, run_label: "Refresh everything" }, /run_label/],
    ["undeclared select_param", { ...base, outputs: [{ id: "x", kind: "Table", select_param: "nope" }] }, /select_param/],
    ["interval below 60 s", { ...base, refresh: { IntervalSeconds: 30 } }, /IntervalSeconds/],
    ["default out of range", { ...base, params: [{ id: "w", label: "W", kind: { Number: { min: 0, max: 1, step: 0.05 } }, default_json: "2", required: false }] }, /default/],
    ["duplicate output", { ...base, outputs: [{ id: "a", kind: "Kpi" }, { id: "a", kind: "Text" }] }, /duplicate output/],
    ["empty enum", { ...base, params: [{ id: "e", label: "E", kind: { Enum: { choices: [] } }, default_json: null, required: false }] }, /no choices/],
  ])("rejects %s", (_n, spec, re) => {
    expect(specViolations(spec).join("\n")).toMatch(re);
  });
});
