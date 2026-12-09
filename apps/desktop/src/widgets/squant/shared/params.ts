// ParamSpec values (SPEC-0016 §4.5): default parsing, `key=value` modifier parsing and validation
// against the spec. Pure functions, shared by the control bar and the host.
import type { DotWidgetSpec, ParamKind, ParamSpec } from "../apps/contracts";

export type ParamValue = string | number | boolean | null;
export type ParamValues = Record<string, ParamValue>;

export const FIGI_RE = /^FIGI:[A-Z0-9]{12}$/;
export const TIMESTAMP_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:\d{2})$/;
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

/** Extra per-app validators (`APP.param` → message or undefined), e.g. `.TECHA` `sma` lists. */
export type ParamValidator = (v: ParamValue) => string | undefined;

export function kindName(k: ParamKind): string {
  return typeof k === "string" ? k : (Object.keys(k)[0] ?? "Text");
}

export function defaultValue(p: ParamSpec): ParamValue {
  if (p.default_json === null) return null;
  try {
    const v: unknown = JSON.parse(p.default_json);
    return typeof v === "string" || typeof v === "number" || typeof v === "boolean" ? v : null;
  } catch {
    return null;
  }
}

/** Coerces text typed by the user (or a modifier) to the param's value type; undefined = invalid. */
export function coerce(p: ParamSpec, raw: string): ParamValue | undefined {
  const k = p.kind;
  const t = raw.trim();
  if (t === "") return p.required ? undefined : null;
  if (k === "Bool") return t === "true" || t === "1" ? true : t === "false" || t === "0" ? false : undefined;
  if (typeof k === "object" && "Number" in k) {
    const n = Number(t);
    return Number.isFinite(n) ? n : undefined;
  }
  if (typeof k === "object" && "Integer" in k) {
    const n = Number(t);
    return Number.isInteger(n) ? n : undefined;
  }
  return t;
}

/** Validation message for a value, or undefined when valid. */
export function validate(p: ParamSpec, v: ParamValue, extra?: ParamValidator): string | undefined {
  if (v === null) return p.required ? `${p.label} is required` : undefined;
  const k = p.kind;
  let msg: string | undefined;
  if (typeof k === "object" && "Number" in k) {
    const { min, max } = k.Number;
    if (typeof v !== "number") msg = "number expected";
    else if (min !== null && v < min) msg = `≥ ${min}`;
    else if (max !== null && v > max) msg = `≤ ${max}`;
  } else if (typeof k === "object" && "Integer" in k) {
    const { min, max } = k.Integer;
    if (typeof v !== "number" || !Number.isInteger(v)) msg = "integer expected";
    else if (min !== null && v < min) msg = `≥ ${min}`;
    else if (max !== null && v > max) msg = `≤ ${max}`;
  } else if (typeof k === "object" && "Text" in k) {
    if (typeof v !== "string" || v.length > k.Text.max_len) msg = `at most ${k.Text.max_len} characters`;
  } else if (typeof k === "object" && "Enum" in k) {
    if (typeof v !== "string" || !k.Enum.choices.includes(v)) msg = `one of ${k.Enum.choices.join(", ")}`;
  } else if (k === "Bool") {
    if (typeof v !== "boolean") msg = "true or false";
  } else if (k === "Date") {
    if (typeof v !== "string" || !DATE_RE.test(v)) msg = "YYYY-MM-DD";
  } else if (k === "Timestamp") {
    if (typeof v !== "string" || !TIMESTAMP_RE.test(v)) msg = "RFC 3339 UTC instant";
  } else if (k === "AsOf") {
    if (typeof v !== "string" || (v !== "now" && !TIMESTAMP_RE.test(v))) msg = "now or an RFC 3339 instant";
  } else if (k === "Figi") {
    // Rule D1: canonical identifiers only (a bare ticker is never a value).
    if (typeof v !== "string" || !FIGI_RE.test(v)) msg = "canonical FIGI:… identifier";
  } else if (k === "Universe") {
    if (typeof v !== "string" || v.trim() === "") msg = "SQQ universe expression";
  }
  return msg ?? extra?.(v);
}

/**
 * Parses a `ctx.modifier` (`key=value key2="a b"`) against the spec. Unknown keys and invalid values
 * are returned as errors and never applied.
 */
export function parseModifier(spec: DotWidgetSpec, modifier: string | undefined): { values: ParamValues; errors: string[] } {
  const values: ParamValues = {};
  const errors: string[] = [];
  if (modifier === undefined || modifier.trim() === "") return { values, errors };
  for (const m of modifier.matchAll(/([A-Za-z_][A-Za-z0-9_]*)=("([^"]*)"|\S+)/g)) {
    const key = m[1] ?? "";
    const raw = m[3] ?? m[2] ?? "";
    const p = spec.params.find((x) => x.id === key);
    if (p === undefined) {
      errors.push(`unknown parameter \`${key}\``);
      continue;
    }
    const v = coerce(p, raw);
    const bad = v === undefined ? "invalid value" : validate(p, v);
    if (bad !== undefined || v === undefined) errors.push(`${key}: ${bad ?? "invalid value"}`);
    else values[key] = v;
  }
  return { values, errors };
}

/** Initial values: defaults, then valid modifier overrides. */
export function initialValues(spec: DotWidgetSpec, overrides: ParamValues = {}): ParamValues {
  const out: ParamValues = {};
  for (const p of spec.params) out[p.id] = p.id in overrides ? (overrides[p.id] ?? null) : defaultValue(p);
  return out;
}

/** Params that a `select_param` output sets (rendered as a selection chip, not an input). */
export function selectionParams(spec: DotWidgetSpec): Set<string> {
  return new Set(spec.outputs.map((o) => o.select_param).filter((x): x is string => typeof x === "string" && x !== ""));
}
