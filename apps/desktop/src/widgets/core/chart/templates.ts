// Chart templates (SPEC-0008 §4.4 "Templates"). Pure: validation and (de)serialisation only;
// the widget stores the JSON through C4 under namespace `chart.templates`, key = template name.
import type { ChartInterval, PriceAdjustmentMode } from "./core/types";
import { INTERVALS } from "./core/types";
import type { IndicatorId, IndicatorParams } from "./indicators/registry";
import { getIndicator, macdOrderStatement, normalizeParams } from "./indicators/registry";

export const TEMPLATE_NAMESPACE = "chart.templates";

export type ChartType = "Candles" | "Bars" | "Hollow candles" | "Line" | "Area" | "Baseline" | "Heikin-Ashi";
export const CHART_TYPES: readonly ChartType[] = [
  "Candles",
  "Bars",
  "Hollow candles",
  "Line",
  "Area",
  "Baseline",
  "Heikin-Ashi",
];

export const ADJUSTMENT_MODES: readonly PriceAdjustmentMode[] = ["Raw", "SplitAdjusted", "TotalReturn"];

export interface TemplateIndicator {
  readonly id: IndicatorId;
  readonly params: IndicatorParams;
}

export interface ChartTemplateV1 {
  readonly v: 1;
  readonly interval: ChartInterval;
  readonly chartType: ChartType;
  readonly indicators: readonly TemplateIndicator[];
  readonly adjustment: PriceAdjustmentMode;
}

/** Fallbacks for unreadable top-level fields (adjustment default `Split adj.`, §4.4). */
export const DEFAULT_TEMPLATE: ChartTemplateV1 = {
  v: 1,
  interval: "D",
  chartType: "Candles",
  indicators: [],
  adjustment: "SplitAdjusted",
};

export interface TemplateValidation {
  /** null when the value is not a version-1 template object at all. */
  readonly template: ChartTemplateV1 | null;
  /** Statements to show inline, in order (dropped indicators, clamped parameters, replaced fields). */
  readonly statements: readonly string[];
}

function oneOf<T extends string>(list: readonly T[], v: unknown): v is T {
  return typeof v === "string" && (list as readonly string[]).includes(v);
}

/**
 * Validates a stored template against the indicator registry (§4.4.4): an unknown indicator id is
 * dropped with a statement; parameters are clamped to their bounds (with a statement), integer
 * parameters are rounded, a missing parameter takes its default, unknown parameter keys are dropped;
 * a MACD whose fast ≥ slow after this is rejected (dropped) with the inline statement. An unreadable
 * interval, chart type or adjustment is replaced by the DEFAULT_TEMPLATE value with a statement.
 */
export function validateTemplate(raw: unknown): TemplateValidation {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw) || (raw as { v?: unknown }).v !== 1) {
    return { template: null, statements: ["This template could not be read (not a version 1 chart template)."] };
  }
  const r = raw as Record<string, unknown>;
  const statements: string[] = [];

  let interval: ChartInterval = DEFAULT_TEMPLATE.interval;
  if (oneOf(INTERVALS, r["interval"])) interval = r["interval"];
  else statements.push(`Unknown interval in template; ${DEFAULT_TEMPLATE.interval} is used.`);

  let chartType: ChartType = DEFAULT_TEMPLATE.chartType;
  if (oneOf(CHART_TYPES, r["chartType"])) chartType = r["chartType"];
  else statements.push(`Unknown chart type in template; ${DEFAULT_TEMPLATE.chartType} is used.`);

  let adjustment: PriceAdjustmentMode = DEFAULT_TEMPLATE.adjustment;
  if (oneOf(ADJUSTMENT_MODES, r["adjustment"])) adjustment = r["adjustment"];
  else statements.push("Unknown adjustment in template; Split adj. is used.");

  const indicators: TemplateIndicator[] = [];
  const list = r["indicators"];
  if (list !== undefined && !Array.isArray(list)) statements.push("The template's indicator list could not be read.");
  if (Array.isArray(list)) {
    for (const item of list as unknown[]) {
      const id = typeof item === "object" && item !== null ? (item as { id?: unknown }).id : undefined;
      if (typeof id !== "string") {
        statements.push("An unreadable indicator entry was dropped.");
        continue;
      }
      const def = getIndicator(id);
      if (def === undefined) {
        statements.push(`Unknown indicator "${id}" was dropped.`);
        continue;
      }
      const norm = normalizeParams(def, (item as { params?: unknown }).params);
      statements.push(...norm.statements);
      if (def.id === "MACD") {
        const fast = norm.params["fast"] as number;
        const slow = norm.params["slow"] as number;
        if (fast >= slow) {
          statements.push(`${macdOrderStatement(fast, slow)} MACD was dropped.`);
          continue;
        }
      }
      indicators.push({ id: def.id, params: norm.params });
    }
  }
  return { template: { v: 1, interval, chartType, indicators, adjustment }, statements };
}

/** JSON value stored under `chart.templates` / <name>. */
export function serializeTemplate(t: ChartTemplateV1): string {
  return JSON.stringify({
    v: 1,
    interval: t.interval,
    chartType: t.chartType,
    indicators: t.indicators.map((i) => ({ id: i.id, params: { ...i.params } })),
    adjustment: t.adjustment,
  });
}

/** Parses and validates a stored JSON value; malformed JSON gives a null template with a statement. */
export function parseTemplate(json: string): TemplateValidation {
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    return { template: null, statements: ["This template could not be read (malformed JSON)."] };
  }
  return validateTemplate(raw);
}
