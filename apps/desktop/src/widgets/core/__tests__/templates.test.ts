// SPEC-0008 §4.4 "Templates" / §7 "Indicators (A2)": template loading against the §4.4.4 registry.
import { describe, expect, it } from "vitest";
import {
  CHART_TYPES,
  DEFAULT_TEMPLATE,
  TEMPLATE_NAMESPACE,
  parseTemplate,
  serializeTemplate,
  validateTemplate,
} from "../chart/templates";
import type { ChartTemplateV1 } from "../chart/templates";

const base = { v: 1, interval: "D", chartType: "Candles", adjustment: "SplitAdjusted" } as const;

describe("chart templates", () => {
  it("namespace and chart types", () => {
    expect(TEMPLATE_NAMESPACE).toBe("chart.templates");
    expect(CHART_TYPES).toEqual(["Candles", "Bars", "Hollow candles", "Line", "Area", "Baseline", "Heikin-Ashi"]);
  });

  it("clamps an out-of-range n to its bounds", () => {
    const r = validateTemplate({
      ...base,
      indicators: [
        { id: "SMA", params: { n: 5000 } },
        { id: "RSI", params: { n: 1 } },
        { id: "BB", params: { n: 20, k: 50 } },
      ],
    });
    expect(r.template?.indicators).toEqual([
      { id: "SMA", params: { n: 1000 } },
      { id: "RSI", params: { n: 2 } },
      { id: "BB", params: { n: 20, k: 10 } },
    ]);
    expect(r.statements).toEqual([
      "SMA Length 5000 is out of range; clamped to 1000.",
      "RSI Length 1 is out of range; clamped to 2.",
      "Bollinger Bands Multiplier 50 is out of range; clamped to 10.",
    ]);
  });

  it("drops an unknown indicator id with a statement and keeps the rest", () => {
    const r = validateTemplate({
      ...base,
      indicators: [{ id: "ICHIMOKU", params: { n: 9 } }, { id: "EMA", params: { n: 21 } }, { params: {} }],
    });
    expect(r.template?.indicators).toEqual([{ id: "EMA", params: { n: 21 } }]);
    expect(r.statements).toEqual(['Unknown indicator "ICHIMOKU" was dropped.', "An unreadable indicator entry was dropped."]);
  });

  it("rounds integer parameters and keeps real ones", () => {
    const r = validateTemplate({
      ...base,
      indicators: [
        { id: "SMA", params: { n: 20.4 } },
        { id: "EMA", params: { n: 20.5 } },
        { id: "BB", params: { n: 19.6, k: 2.25 } },
      ],
    });
    expect(r.template?.indicators).toEqual([
      { id: "SMA", params: { n: 20 } },
      { id: "EMA", params: { n: 21 } },
      { id: "BB", params: { n: 20, k: 2.25 } },
    ]);
    expect(r.statements).toEqual([]);
  });

  it("a missing parameter takes its default; unknown parameter keys are dropped", () => {
    const r = validateTemplate({
      ...base,
      indicators: [
        { id: "MACD", params: { slow: 30 } },
        { id: "BB" },
        { id: "RSI", params: { n: "x", extra: 3 } },
        { id: "VWAP", params: { n: 3 } },
      ],
    });
    expect(r.template?.indicators).toEqual([
      { id: "MACD", params: { fast: 12, slow: 30, signal: 9 } },
      { id: "BB", params: { n: 20, k: 2 } },
      { id: "RSI", params: { n: 14 } },
      { id: "VWAP", params: {} },
    ]);
    expect(r.statements).toEqual(["RSI Length was not a number; the default 14 is used."]);
  });

  it("rejects a MACD whose fast >= slow after normalisation", () => {
    const r = validateTemplate({ ...base, indicators: [{ id: "MACD", params: { fast: 40, slow: 26, signal: 9 } }] });
    expect(r.template?.indicators).toEqual([]);
    expect(r.statements).toEqual(["MACD Fast (40) must be less than Slow (26). MACD was dropped."]);
  });

  it("replaces unreadable top-level fields with defaults and a statement", () => {
    const r = validateTemplate({ v: 1, interval: "2h", chartType: "Renko", adjustment: "Dividends", indicators: {} });
    expect(r.template).toEqual(DEFAULT_TEMPLATE);
    expect(r.statements).toHaveLength(4);
    expect(validateTemplate({ ...base }).template?.indicators).toEqual([]);
  });

  it("returns no template for a value that is not a v1 template", () => {
    for (const raw of [null, 3, "x", [], { ...base, v: 2, indicators: [] }, { interval: "D" }]) {
      const r = validateTemplate(raw);
      expect(r.template).toBeNull();
      expect(r.statements).toHaveLength(1);
    }
    expect(parseTemplate("{not json").template).toBeNull();
  });

  it("serialize -> parse round-trips", () => {
    const t: ChartTemplateV1 = {
      v: 1,
      interval: "15m",
      chartType: "Heikin-Ashi",
      adjustment: "Raw",
      indicators: [
        { id: "VWAP", params: {} },
        { id: "BB", params: { n: 30, k: 2.5 } },
        { id: "MACD", params: { fast: 5, slow: 35, signal: 5 } },
      ],
    };
    const json = serializeTemplate(t);
    expect(JSON.parse(json)).toEqual(t);
    expect(parseTemplate(json)).toEqual({ template: t, statements: [] });
  });
});
