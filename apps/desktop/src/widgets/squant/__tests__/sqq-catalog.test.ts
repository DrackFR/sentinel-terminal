// SPEC-0016 §4.10 / SPEC-0015 §4.5: the demo registry, field catalog and dataset fixtures conform
// to `squant.functions.v1` / `squant.fields.v1`, and every registry example compiles on the demo
// compiler (bare expressions wrapped into a full query).
import { describe, expect, it } from "vitest";
import { demoDatasets, demoFields, demoFunctions } from "../demo/fixtures";
import { compileDemo } from "../demo/query";
import { isFieldParamType, isParamType } from "../sqq/forms";

const fns = demoFunctions();
const fields = demoFields();
const datasets = demoDatasets();
const AS_OF = "2026-12-07T21:00:00Z";
const wrap = (sqq: string): string => (/^\s*universe\b/.test(sqq) ? sqq : `universe members("IDX:DEMO50") | select x = ${sqq} | as_of ${AS_OF}`);

const ENTRY_KEYS = ["name", "namespace", "axis", "params", "returns", "alias_of", "aliases", "datasets", "pit", "doc", "examples"];
const PARAM_KEYS = ["name", "type", "required", "default", "doc"];
const AXES = new Set(["time", "cross_section", "scalar", "lookup", "universe", "stage", "output_option", "meta"]);
const NAMESPACES = new Set(["ts", "xs", "scalar", "string", "date", "lookup", "universe", "stage", "option", "meta"]);

describe("demo function registry (squant.functions.v1)", () => {
  it(`has the v1 envelope and ${fns.entries.length} entries with exactly the v1 keys in order`, () => {
    expect(Object.keys(fns)).toEqual(["version", "catalog_version", "entries"]);
    expect(fns.version).toBe("squant.functions.v1");
    expect(fns.catalog_version).toBe("squant.fields.v1");
    for (const e of fns.entries) {
      expect(Object.keys(e), e.name).toEqual(ENTRY_KEYS);
      for (const p of e.params) expect(Object.keys(p), `${e.name}.${p.name}`).toEqual(PARAM_KEYS);
      for (const x of e.examples) expect(Object.keys(x)).toEqual(["sqq", "doc"]);
      expect(AXES.has(e.axis), e.name).toBe(true);
      expect(NAMESPACES.has(e.namespace), e.name).toBe(true);
      expect(e.doc.length, e.name).toBeGreaterThan(10);
      expect(e.pit.length, e.name).toBeGreaterThan(10);
      expect(e.examples.length, e.name).toBeGreaterThanOrEqual(1);
    }
  });

  it("is sorted by name with unique names", () => {
    const names = fns.entries.map((e) => e.name);
    expect(new Set(names).size).toBe(names.length);
    expect([...names].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))).toEqual(names);
  });

  it("aliases are exactly the inverse of alias_of", () => {
    const byName = new Map(fns.entries.map((e) => [e.name, e]));
    const inverse = new Map<string, string[]>();
    for (const e of fns.entries) {
      if (e.alias_of === null) continue;
      expect(byName.has(e.alias_of), `${e.name} → ${e.alias_of}`).toBe(true);
      inverse.set(e.alias_of, [...(inverse.get(e.alias_of) ?? []), e.name]);
    }
    for (const e of fns.entries) expect([...e.aliases].sort(), e.name).toEqual((inverse.get(e.name) ?? []).sort());
  });

  it("covers the SPEC-0015 §4.6.4 functions, universe constructors, stages, options and accessors", () => {
    const names = new Set(fns.entries.map((e) => e.name));
    const must = [
      ...["avg", "sum", "min", "max", "median", "std", "var", "skew", "kurt", "quantile", "first", "last", "count", "product", "cagr", "cumsum", "cumprod", "cummax", "cummin", "lag", "diff", "pct_change", "ret", "cumret", "ewm", "corr", "cov", "beta", "alpha", "rsq"].map((n) => `ts.${n}`),
      "rolling",
      ...["rank", "pct_rank", "zscore", "demean", "winsorize", "bucket", "neutralize", "top", "bottom", "avg", "sum", "median", "min", "max", "std", "var", "skew", "kurt", "count", "quantile", "wavg", "corr", "cov"].map((n) => `xs.${n}`),
      "of",
      ...["abs", "sign", "sqrt", "exp", "log", "log10", "ceil", "floor", "round", "mod", "pow", "clip", "least", "greatest", "coalesce", "if_else", "is_null"],
      ...["lower", "upper", "len", "contains", "starts_with", "ends_with", "concat", "year", "quarter", "month", "day", "weekday", "days_between", "eval_date"],
      ...["lag", "diff", "pct_change", "ret", "cumret", "ewm", "rolling_mean", "rolling_std", "rolling_sum", "rolling_min", "rolling_max", "rank", "pct_rank", "zscore", "demean", "winsorize", "bucket", "neutralize"],
      ...["ids", "members", "watchlist", "saved", "screen", "holdings", "portfolio", "peers", "all", "listing", "primary"],
      ...["universe", "let", "where", "select", "group by", "dates", "as_of", "order", "limit", "shape", "options"],
      ...["options.nulls", "options.sort", "options.date_format", "options.scale", "options.addcols"],
      ...[".date", ".known_at", ".period_end", ".vintage_id", ".currency"],
    ];
    expect(must.filter((n) => !names.has(n))).toEqual([]);
    // Axis-ambiguous bare aggregates are not registry names (E220).
    for (const n of ["avg", "sum", "median", "count", "min", "max", "wavg"]) expect(names.has(n)).toBe(false);
  });

  it("every example compiles with the demo compiler (bare expressions wrapped)", () => {
    const failures: string[] = [];
    let n = 0;
    for (const e of fns.entries)
      for (const x of e.examples) {
        n += 1;
        const res = compileDemo(wrap(x.sqq), fns, fields);
        if (!res.ok) failures.push(`${e.name}: ${x.sqq} → ${res.errors.map((er) => `${er.code} ${er.message}`).join("; ")}`);
      }
    expect(failures).toEqual([]);
    expect(n).toBeGreaterThanOrEqual(fns.entries.length);
  });

  it("every gating dataset is listed by catalog.datasets", () => {
    const ids = new Set(datasets.map((d) => d.id));
    const missing = [...fns.entries.flatMap((e) => e.datasets), ...fields.fields.map((f) => f.dataset)].filter((d) => !ids.has(d));
    expect(missing).toEqual([]);
  });
});

describe("demo field catalog (squant.fields.v1) and datasets", () => {
  it(`has ${fields.fields.length} fields with the FieldEntry shape`, () => {
    expect(fields.version).toBe("squant.fields.v1");
    const keys = ["id", "dataset", "value_type", "unit", "pit", "adjustment_sensitive", "params", "meta", "period_model", "derivation", "doc"];
    for (const f of fields.fields) {
      expect(Object.keys(f), f.id).toEqual(keys);
      expect(["f64", "i64", "bool", "utf8", "date"]).toContain(f.value_type);
      expect(["market_event", "bitemporal", "reference", "derived"]).toContain(f.pit);
      expect(["none", "actual", "estimate"]).toContain(f.period_model);
      for (const m of f.meta) expect(["date", "known_at", "period_end", "vintage_id", "currency"]).toContain(m);
      for (const p of f.params) for (const k of ["name", "type", "default", "doc"]) expect(p, `${f.id}.${p.name}`).toHaveProperty(k);
      expect(f.doc.length).toBeGreaterThan(10);
    }
  });

  it("covers the SPEC-0015 §4.5.1 initial catalog with the A1 additions", () => {
    const ids = new Set(fields.fields.map((f) => f.id));
    const must = [
      ...["open", "high", "low", "close", "volume", "turnover", "return"].map((n) => `px.${n}`),
      "ca.dividend_cash",
      "ca.split_ratio",
      "macro",
      ...["revenue", "ebit", "ebitda", "net_income", "eps_diluted", "total_assets", "total_equity", "total_debt", "operating_cash_flow", "capex", "shares_outstanding"].map((n) => `fa.${n}`),
      ...["mkt.market_cap", "val.pe", "val.pb", "val.ev_ebitda", "qual.roe", "qual.net_debt_ebitda"],
      ...["name", "asset_class", "country", "mic", "sector", "currency", "lei", "open_data_id"].map((n) => `ref.${n}`),
      "fx.close",
      "kpi",
      ...["eps", "revenue", "ebitda", "ebit", "net_income", "dps", "target_price"].map((n) => `est.${n}`),
      ...["weight", "quantity", "market_value", "rank"].map((n) => `member.${n}`),
    ];
    expect(must.filter((n) => !ids.has(n))).toEqual([]);
    const fa = fields.fields.find((f) => f.id === "fa.revenue");
    expect(fa?.params.map((p) => p.name)).toEqual(["period", "offset", "fiscal", "year_end", "calendarize"]);
  });

  it("field and function namespaces are disjoint; reserved namespaces are empty", () => {
    const fieldNs = new Set(fields.fields.map((f) => f.id.split(".")[0]));
    for (const ns of ["ts", "xs"]) expect(fieldNs.has(ns)).toBe(false);
    for (const ns of ["ta", "user", "seg", "own", "esg", "rating"]) expect(fieldNs.has(ns)).toBe(false);
  });

  it("datasets carry an availability state", () => {
    for (const d of datasets) {
      expect(["available", "demo data only", "unavailable"]).toContain(d.state);
      expect(d.available).toBe(d.state !== "unavailable");
    }
    expect(datasets.find((d) => d.id === "estimates_pit")?.state).toBe("demo data only");
  });

  it("B2: functions and fields use only the canonical SPEC-0015 §4.3 dataset ids", () => {
    const used = new Set([...fns.entries.flatMap((e) => e.datasets), ...fields.fields.map((f) => f.dataset)]);
    expect([...used].filter((d) => !CANONICAL_DATASETS.includes(d))).toEqual([]);
    // Reference fields live in entity_map; FX bars are OHLCV bars.
    expect(new Set(fields.fields.filter((f) => f.id.startsWith("ref.")).map((f) => f.dataset))).toEqual(new Set(["entity_map"]));
    expect(fields.fields.find((f) => f.id === "fx.close")?.dataset).toBe("raw_ohlcv");
    expect(fields.fields.find((f) => f.id === "macro")?.dataset).toBe("macro_pit_vintages");
    expect(fields.fields.find((f) => f.id === "kpi")?.dataset).toBe("extracted_kpis");
    expect(fns.entries.find((e) => e.name === "members")?.datasets).toContain("index_membership_pit");
  });

  it("(a) every function and field param type is in its closed vocabulary", () => {
    const bad = [
      ...fns.entries.flatMap((e) => e.params.filter((p) => !isParamType(p.type)).map((p) => `${e.name}.${p.name}: ${p.type}`)),
      ...fields.fields.flatMap((f) => f.params.filter((p) => !isFieldParamType(p.type)).map((p) => `${f.id}.${p.name}: ${p.type}`)),
    ];
    expect(bad).toEqual([]);
    // squant.functions.v1 (SPEC-0015 A1.1, P-2): closed list, no variadic marker, no enum(…) type.
    for (const t of ["string", "dbound", "word", "reducer", "by", "predicate", "syntax"]) expect(isParamType(t), t).toBe(true);
    for (const t of ["enum(a|b)", "id", "id...", "key", "num...", "strset", "uexpr", "expr", "timestamp", "int_range", "enum", "enum()"]) expect(isParamType(t), t).toBe(false);
    // squant.fields.v1 keeps its `enum(a|b)` value lists.
    expect(isFieldParamType("enum(a|b)")).toBe(true);
    for (const t of ["enum", "enum()", "id...", "strset"]) expect(isFieldParamType(t), t).toBe(false);
  });
});

const CANONICAL_DATASETS = ["raw_ohlcv", "corporate_actions", "macro_pit_vintages", "extracted_kpis", "fundamentals_pit", "entity_map", "index_membership_pit", "estimates_pit", "holdings_pit", "peers", "portfolios"];
