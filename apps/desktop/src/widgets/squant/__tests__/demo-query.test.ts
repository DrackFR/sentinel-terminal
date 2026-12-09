// Demo `query.compile` shape check (SPEC-0016 §4.15): codes E301 (missing as_of), E321 (wall clock),
// E221 (unknown name), E220 (ambiguous bare aggregate); dotted calls and grammar words are accepted.
import { describe, expect, it } from "vitest";
import { compileDemo } from "../demo/query";
import type { FieldsCatalog, FunctionsRegistry } from "../shared/dto";

const fns: FunctionsRegistry = {
  version: "squant.functions.v1",
  catalog_version: "squant.fields.v1",
  entries: ["ts.avg", "xs.zscore", "members"].map((name) => ({ name, namespace: name.split(".")[0] ?? "", axis: "time", params: [], returns: "f64", alias_of: null, aliases: [], datasets: [], pit: "", doc: "", examples: [] })),
};
const fields: FieldsCatalog = {
  version: "squant.fields.v1",
  fields: ["px.close", "ref.sector", "qual.roe"].map((id) => ({ id, dataset: "x", value_type: "f64", unit: "price", pit: "market_event", adjustment_sensitive: false, params: [], meta: ["known_at"], period_model: "none", derivation: null, doc: "" })),
};
const Q = (body: string): string => `universe members("IDX:DEMO50") | ${body} | as_of 2026-12-07T21:00:00Z`;
const codes = (t: string): string[] => {
  const r = compileDemo(t, fns, fields);
  return r.ok ? [] : r.errors.map((e) => e.code);
};

describe("demo query.compile", () => {
  it("accepts dotted calls, META accessors and grammar words before parentheses", () => {
    expect(codes(Q("select a = ts.avg(px.close, 20B), z = xs.zscore(qual.roe, by = ref.sector), k = px.close.known_at"))).toEqual([]);
    expect(codes(Q("where px.close > 1 and (qual.roe < 2) | dates 2024-01-01..2024-12-31 freq M fill prev(5)"))).toEqual([]);
  });
  it("reports E301 for a missing as_of and E321 for wall-clock words", () => {
    expect(codes('universe members("IDX:DEMO50") | select c = px.close')).toContain("E301");
    expect(codes('universe members("IDX:DEMO50") | select c = px.close | as_of now')).toContain("E321");
  });
  it("reports E221 for unknown names and E220 for bare aggregates", () => {
    expect(codes(Q("select a = ts.average(px.close, 20B)"))).toContain("E221");
    expect(codes(Q("select a = px.closing"))).toContain("E221");
    expect(codes(Q("select a = avg(px.close)"))).toContain("E220");
  });
});

describe("demo compiler suggestions (N2)", () => {
  it("suggests by edit distance: xs.zscroe → xs.zscore first", async () => {
    const { nearest } = await import("../demo/query");
    expect(nearest("xs.zscroe", ["bucket", "concat", "cumret", "xs.zscore", "xs.rank", "ts.avg"])[0]).toBe("xs.zscore");
    const r = compileDemo(Q("select a = xs.zscroe(qual.roe)"), fns, fields);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.errors.find((e) => e.code === "E221")?.hint).toMatch(/^Did you mean: xs\.zscore/);
  });
});
