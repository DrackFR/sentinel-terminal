// TypeScript port of the SPEC-0009 §4.11 `DotWidgetSpec` validation rules (A1/A2): name pattern,
// run_label length, ParamKind ranges, defaults that satisfy their kind, unique ids, declared
// `select_param`s and the IntervalSeconds floor. The host refuses a spec that fails them.
import type { DotWidgetSpec, OutputKind } from "./contracts";
import { defaultValue, validate } from "../shared/params";

const NAME_RE = /^[A-Z][A-Z0-9_]{1,15}$/;
const KINDS: readonly OutputKind[] = ["Table", "TimeSeries", "Scatter", "Heatmap", "Histogram", "BoxPlot", "Kpi", "Text", "Bar", "Line", "Radar", "Choropleth"];
const I64_SAFE = Number.MAX_SAFE_INTEGER;

/** Violations of the SPEC-0009 rules (empty = valid). */
export function specViolations(spec: DotWidgetSpec): string[] {
  const out: string[] = [];
  if (!NAME_RE.test(spec.name)) out.push(`name \`${spec.name}\` must match ${NAME_RE.source}`);
  if (spec.title.trim() === "") out.push("title is empty");
  if (spec.run_label !== undefined && spec.run_label !== null && (spec.run_label.length === 0 || [...spec.run_label].length > 12)) out.push("run_label must be 1–12 characters");
  if (typeof spec.refresh === "object" && !(Number.isInteger(spec.refresh.IntervalSeconds) && spec.refresh.IntervalSeconds >= 60)) out.push("IntervalSeconds must be an integer >= 60");
  const ids = new Set<string>();
  for (const p of spec.params) {
    if (ids.has(p.id)) out.push(`duplicate param \`${p.id}\``);
    ids.add(p.id);
    if (!/^[a-z_][a-z0-9_]*$/.test(p.id)) out.push(`param id \`${p.id}\` is not an identifier`);
    const k = p.kind;
    if (typeof k === "object" && "Text" in k && !(Number.isInteger(k.Text.max_len) && k.Text.max_len >= 0 && k.Text.max_len <= 65535)) out.push(`${p.id}: max_len must be a u16`);
    if (typeof k === "object" && "Integer" in k) {
      const { min, max } = k.Integer;
      for (const v of [min, max]) if (v !== null && !(Number.isInteger(v) && Math.abs(v) <= I64_SAFE)) out.push(`${p.id}: Integer bounds must be integers`);
      if (min !== null && max !== null && min > max) out.push(`${p.id}: min > max`);
    }
    if (typeof k === "object" && "Number" in k) {
      const { min, max, step } = k.Number;
      if (min !== null && max !== null && min > max) out.push(`${p.id}: min > max`);
      if (step !== null && !(step > 0)) out.push(`${p.id}: step must be > 0`);
    }
    if (typeof k === "object" && "Enum" in k) {
      if (k.Enum.choices.length === 0) out.push(`${p.id}: Enum has no choices`);
      if (new Set(k.Enum.choices).size !== k.Enum.choices.length) out.push(`${p.id}: duplicate Enum choices`);
    }
    if (p.default_json !== null) {
      const dv = defaultValue(p);
      const bad = dv === null ? "default_json is not a scalar JSON value" : validate(p, dv);
      if (bad !== undefined) out.push(`${p.id}: default ${p.default_json} invalid (${bad})`);
    }
    if (p.group !== undefined && p.group !== null && p.group.trim() === "") out.push(`${p.id}: empty group`);
  }
  const outIds = new Set<string>();
  for (const o of spec.outputs) {
    if (outIds.has(o.id)) out.push(`duplicate output \`${o.id}\``);
    outIds.add(o.id);
    if (!KINDS.includes(o.kind)) out.push(`${o.id}: unknown OutputKind ${String(o.kind)}`);
    if (o.select_param !== undefined && o.select_param !== null && !ids.has(o.select_param)) out.push(`${o.id}: select_param \`${o.select_param}\` is not a declared param`);
    if (o.tab !== undefined && o.tab !== null && o.tab.trim() === "") out.push(`${o.id}: empty tab`);
  }
  if (spec.outputs.length === 0) out.push("no outputs");
  return out;
}
