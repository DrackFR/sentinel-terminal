// Render-option sanitizer (SPEC-0016 §4.5, A1.1 P-1). Every renderer reads its options only through
// `sanitizeOptions(kind, raw)`: the top-level keys are exactly `RENDER_OPTION_KEYS[kind]` (the frozen
// table of §4.5), every value is checked against the `RenderOptions` types of `apps/contracts.ts`,
// and anything else — an unknown key, a value of the wrong type, a colour or tone that is not a
// token name of the closed lists — is dropped (treated as absent). Values come from untrusted
// `squant.render` metadata, so strings are length-capped and arrays bounded.
import { CHART_FORMATS, COLOR_TOKENS, DASH_STYLES, RENDER_OPTION_KEYS, type RenderOptionsByKind, TABLE_FORMATS, TONE_TOKENS } from "../contracts";

type Check = (v: unknown) => unknown;

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const has = (o: Record<string, unknown>, k: string): boolean => Object.prototype.hasOwnProperty.call(o, k);

/** Short text (labels, titles); longer values are dropped, not cut. */
const str =
  (max = 200): Check =>
  (v) =>
    typeof v === "string" && v.length <= max ? v : undefined;
const bool: Check = (v) => (typeof v === "boolean" ? v : undefined);
const num: Check = (v) => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
const oneOf =
  (list: readonly string[]): Check =>
  (v) =>
    typeof v === "string" && list.includes(v) ? v : undefined;
const lit =
  (x: string | boolean): Check =>
  (v) =>
    v === x ? v : undefined;
const pane: Check = (v) => (v === 0 || v === 1 || v === 2 ? v : undefined);
/** `[lo, hi]` with lo < hi. */
const range: Check = (v) => (Array.isArray(v) && v.length === 2 && num(v[0]) !== undefined && num(v[1]) !== undefined && (v[0] as number) < (v[1] as number) ? [v[0], v[1]] : undefined);
const arr =
  (item: Check, max: number): Check =>
  (v) => {
    if (!Array.isArray(v)) return undefined;
    const out: unknown[] = [];
    for (const x of v.slice(0, max)) {
      const s = item(x);
      if (s !== undefined) out.push(s);
    }
    return out;
  };
/** An object with the listed fields only; `required` fields must survive their check. */
const shape =
  (fields: Readonly<Record<string, Check>>, required: readonly string[] = []): Check =>
  (v) => {
    if (!isObj(v)) return undefined;
    const out: Record<string, unknown> = {};
    for (const [k, check] of Object.entries(fields)) {
      if (!has(v, k)) continue;
      const s = check(v[k]);
      if (s !== undefined) out[k] = s;
    }
    for (const r of required) if (!has(out, r)) return undefined;
    return out;
  };
/** A string-keyed map of checked values (bounded). */
const record =
  (item: Check, max = 200): Check =>
  (v) => {
    if (!isObj(v)) return undefined;
    const out: Record<string, unknown> = {};
    for (const [k, x] of Object.entries(v).slice(0, max)) {
      if (k.length > 128) continue;
      const s = item(x);
      if (s !== undefined) out[k] = s;
    }
    return out;
  };
const either =
  (...checks: Check[]): Check =>
  (v) => {
    for (const c of checks) {
      const s = c(v);
      if (s !== undefined) return s;
    }
    return undefined;
  };

/** A grid track the kit table accepts: `88px`, `12%`, `1.3fr`, `minmax(0, 1.3fr)`, `auto`. */
const TRACK = /^(?:auto|\d{1,4}(?:\.\d{1,3})?(?:px|fr|%)|minmax\(\s*\d{1,4}(?:px)?\s*,\s*\d{1,4}(?:\.\d{1,3})?(?:px|fr|%)\s*\))$/;
const width: Check = (v) => (typeof v === "string" && TRACK.test(v) ? v : undefined);

const colName = str(128);
const label = str(200);
const color = oneOf(COLOR_TOKENS);
const tone = oneOf(TONE_TOKENS);
const chartFormat = oneOf(CHART_FORMATS);
const dash = oneOf(DASH_STYLES);
const guide = shape({ value: num, label, tone }, ["value"]);
const lineSeries = shape({ column: colName, label, color, dash, fill: bool, note: label }, ["column"]);

/** Checks per kind and key; the key set of each kind equals `RENDER_OPTION_KEYS[kind]` (tested). */
export const OPTION_SCHEMAS: { readonly [K in keyof RenderOptionsByKind]: Readonly<Record<string, Check>> } = {
  Table: {
    columns: record(
      shape({
        label,
        format: oneOf(TABLE_FORMATS),
        hidden: bool,
        width,
        tone: lit("signed"),
        tones: record(tone, 50),
        bar: either(bool, shape({ min: num, max: num, diverging: bool })),
      }),
    ),
    heat: shape({ columns: arr(colName, 200), scale: oneOf(["diverging", "sequential"]), range: num, mid: num }, ["columns"]),
    matrix: bool,
    chart: shape({ x: colName, series: arr(lineSeries, 8) }, ["x", "series"]),
    selected: str(512),
    size: lit("xs"),
  },
  TimeSeries: {
    series: arr(
      shape(
        { column: colName, label, type: oneOf(["line", "area", "candle", "histogram", "band"]), pane, color, dash, lower: colName, signed: bool, format: chartFormat },
        ["column"],
      ),
      12,
    ),
    candle: shape({ open: colName, high: colName, low: colName, close: colName }, ["open", "high", "low", "close"]),
    format: chartFormat,
    markers: shape({ column: colName }, ["column"]),
    guides: arr(shape({ value: num, pane, tone, label }, ["value"]), 20),
    sync: str(64),
  },
  Bar: {
    series: arr(shape({ column: colName, label, color, note: label }, ["column"]), 8),
    guides: arr(guide, 20),
    range,
    marked: shape({ categories: arr(str(200), 500), label }, ["categories"]),
    mode: lit("stacked"),
    signed: bool,
    highlight: str(200),
    highlightLabel: label,
    selected: str(512),
    horizontal: bool,
    format: chartFormat,
    yLabel: label,
    xGuides: arr(guide, 20),
    xBands: arr(shape({ from: num, to: num, label, tone }, ["from", "to"]), 20),
    labels: bool,
  },
  Line: {
    series: arr(lineSeries, 8),
    xRange: range,
    edges: shape({ left: label, right: label }),
    xLabel: label,
    yLabel: label,
    xFormat: chartFormat,
    format: chartFormat,
    xGuides: arr(guide, 20),
    guides: arr(guide, 20),
    lastTags: bool,
    yMin: num,
    yMax: num,
    compact: bool,
  },
  Radar: {
    series: arr(shape({ column: colName, label, color, dash, note: label }, ["column"]), 8),
    min: num,
    max: num,
    format: chartFormat,
    values: bool,
  },
  Choropleth: {
    legendTitle: label,
    scale: oneOf(["diverging", "sequential"]),
    mid: num,
    unit: str(16),
    format: chartFormat,
    selected: str(512),
  },
  Kpi: { size: lit("h3"), tiles: bool },
  Text: {},
};

/** Sanitized options of a kind: the typed keys (and nothing else at run time). */
export type Sanitized<K extends keyof RenderOptionsByKind> = RenderOptionsByKind[K] & Readonly<Record<string, unknown>>;

/**
 * The options a renderer of `kind` may read: only the §4.5 keys of that kind, each value checked
 * against its type (wrong types, unknown keys and non-token colours are dropped).
 */
export function sanitizeOptions<K extends keyof RenderOptionsByKind>(kind: K, raw: unknown): Sanitized<K> {
  const out: Record<string, unknown> = {};
  if (!isObj(raw)) return out as unknown as Sanitized<K>;
  const schema = OPTION_SCHEMAS[kind];
  for (const key of RENDER_OPTION_KEYS[kind] as readonly string[]) {
    const check = schema[key];
    if (check === undefined || !has(raw, key)) continue;
    const v = check(raw[key]);
    if (v !== undefined) out[key] = v;
  }
  return out as unknown as Sanitized<K>;
}

/**
 * Host options merged with the output's own `squant.render` options (already parsed through
 * `shared/wire.ts`), then sanitized. The host's `selected` (the run's current selection) wins.
 */
export function mergedOptions<K extends keyof RenderOptionsByKind>(kind: K, base: Readonly<Record<string, unknown>>, fromMeta: Readonly<Record<string, unknown>>): Sanitized<K> {
  const o: Record<string, unknown> = { ...base, ...fromMeta };
  if (base["selected"] !== undefined) o["selected"] = base["selected"];
  return sanitizeOptions(kind, o);
}
