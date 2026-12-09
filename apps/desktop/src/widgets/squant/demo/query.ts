// Demo `query.compile` / `query.run` (SPEC-0016 §4.15): a shape check against the registry and field
// fixtures (stage keywords, balanced strings/parentheses, known names, mandatory `as_of` → E301,
// wall-clock words → E321). It is not the SPEC-0015 compiler; codes and spans follow SPEC-0015 §4.6.12.
import type { CompileResult, FieldsCatalog, FunctionsRegistry, QueryError } from "../shared/dto";
import { buildArrow, dayMs, f64, utf8, date as dateCol, type DemoColumn } from "./arrow";
import { shortHash } from "./apps/types";
import { mulberry32, normal, round } from "./prng";
import { demoEquities } from "./universe";

const STAGES = ["universe", "let", "where", "select", "group", "dates", "as_of", "order", "limit", "shape", "options"];
const SINGLE = new Set(["universe", "dates", "as_of", "group", "order", "limit", "shape", "options"]);
const AMBIGUOUS = new Set(["avg", "sum", "median", "count", "min", "max", "wavg"]);
const META = new Set(["date", "known_at", "period_end", "vintage_id", "currency"]);
/** Grammar words that may precede "(" without being calls (SPEC-0015 §4.6.1). */
const GRAMMAR_WORDS = new Set(["in", "between", "not", "and", "or", "prev", "at", "mic", "scheme", "by", "asc", "desc", "fill", "freq"]);

interface Stage {
  readonly keyword: string;
  readonly body: string;
  readonly start: number;
  readonly end: number;
}

/** Splits on top-level `|` (outside strings and parentheses). Returns undefined + error on imbalance. */
function splitStages(text: string): { stages: Stage[]; error?: QueryError } {
  const stages: Stage[] = [];
  let depth = 0;
  let inStr = false;
  let from = 0;
  const push = (to: number): void => {
    const raw = text.slice(from, to);
    const lead = raw.length - raw.trimStart().length;
    const trimmed = raw.trim();
    const kw = /^[a-z_]+/.exec(trimmed)?.[0] ?? "";
    stages.push({ keyword: kw, body: trimmed.slice(kw.length).trim(), start: from + lead, end: from + lead + trimmed.length });
  };
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (inStr) {
      if (ch === "\\") i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "(") depth += 1;
    else if (ch === ")") {
      depth -= 1;
      if (depth < 0) return { stages, error: { code: "E101", message: "Unbalanced parenthesis", span: [i, i + 1] } };
    } else if (ch === "|" && depth === 0) {
      push(i);
      from = i + 1;
    }
  }
  if (inStr) return { stages, error: { code: "E100", message: "Unterminated string literal", span: [text.lastIndexOf('"'), text.length] } };
  if (depth !== 0) return { stages, error: { code: "E101", message: "Unbalanced parenthesis", span: [text.lastIndexOf("("), text.length] } };
  push(text.length);
  return { stages: stages.filter((s) => s.keyword !== "" || s.body !== "") };
}

/** Levenshtein distance (two-row DP), used to rank "did you mean" hints. */
export function editDistance(a: string, b: string): number {
  if (a === b) return 0;
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i += 1) {
    const cur = [i];
    for (let j = 1; j <= b.length; j += 1) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      cur[j] = Math.min((prev[j] ?? 0) + 1, (cur[j - 1] ?? 0) + 1, (prev[j - 1] ?? 0) + cost);
    }
    prev = cur;
  }
  return prev[b.length] ?? 0;
}

/** Up to three nearest names by edit distance over the full qualified name (ties: same namespace, then name). */
export function nearest(name: string, pool: readonly string[]): string[] {
  const ns = name.includes(".") ? name.slice(0, name.lastIndexOf(".")) : "";
  const scored = [...new Set(pool)].map((p) => {
    const pns = p.includes(".") ? p.slice(0, p.lastIndexOf(".")) : "";
    return { p, d: editDistance(name, p) + (pns === ns ? 0 : 0.5) };
  });
  return scored.sort((x, y) => x.d - y.d || (x.p < y.p ? -1 : 1)).slice(0, 3).map((x) => x.p);
}

/** Masks string literals so name scanning never looks inside them. */
function maskStrings(text: string): string {
  return text.replace(/"(?:[^"\\]|\\.)*"/g, (m) => " ".repeat(m.length));
}

export function compileDemo(text: string, fns: FunctionsRegistry, fields: FieldsCatalog): CompileResult {
  const errors: QueryError[] = [];
  if (new TextEncoder().encode(text).length > 16 * 1024) errors.push({ code: "E110", message: "Query exceeds 16 KiB", span: [0, text.length] });
  const split = splitStages(text);
  if (split.error !== undefined) return { ok: false, errors: [split.error] };
  const seen = new Set<string>();
  for (const s of split.stages) {
    if (!STAGES.includes(s.keyword)) {
      errors.push({ code: "E102", message: `Unknown stage \`${s.keyword || s.body.slice(0, 12)}\``, span: [s.start, s.end], hint: `Stages: ${STAGES.join(", ")}` });
      continue;
    }
    if (SINGLE.has(s.keyword) && seen.has(s.keyword)) errors.push({ code: "E120", message: `Duplicate stage \`${s.keyword}\``, span: [s.start, s.end] });
    seen.add(s.keyword);
    if (s.keyword === "as_of") {
      const v = s.body.split(/\s+/)[0] ?? "";
      if (v === "now" || v === "today") errors.push({ code: "E321", message: "Wall-clock instants are forbidden; use an explicit RFC 3339 instant", span: [s.start, s.end] });
      else if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:\d{2})$/.test(v))
        errors.push({ code: "E103", message: "`as_of` expects an RFC 3339 instant", span: [s.start, s.end] });
    }
  }
  if (!seen.has("as_of")) {
    errors.push({ code: "E301", message: "Missing `as_of` stage: every query needs an explicit knowledge instant (Rule D3)", span: [0, text.length], hint: "Add `| as_of <RFC 3339 instant>`" });
  }
  if (!seen.has("universe")) errors.push({ code: "E104", message: "Missing `universe` stage", span: [0, Math.min(text.length, 1)] });
  // Names: calls must resolve in the registry; dotted references in the catalog or registry.
  const names = new Set<string>();
  for (const e of fns.entries) {
    names.add(e.name);
    for (const a of e.aliases) names.add(a);
  }
  const fieldIds = new Set(fields.fields.map((x) => x.id));
  const masked = maskStrings(text);
  for (const m of masked.matchAll(/\b([a-z_][a-z0-9_]*(?:\.[a-z_][a-z0-9_]*)*)\s*\(/g)) {
    const name = m[1] ?? "";
    const at = m.index ?? 0;
    if (STAGES.includes(name) || GRAMMAR_WORDS.has(name)) continue;
    if (AMBIGUOUS.has(name)) {
      errors.push({ code: "E220", message: `\`${name}\` is ambiguous: name the reduction axis`, span: [at, at + name.length], hint: `ts.${name}(x, <window>) or xs.${name}(x)` });
    } else if (!names.has(name) && !fieldIds.has(name)) {
      errors.push({ code: "E221", message: `Unknown function \`${name}\``, span: [at, at + name.length], hint: `Did you mean: ${nearest(name, [...names]).join(", ")}` });
    }
  }
  for (const m of masked.matchAll(/(?<![\w.])([a-z_][a-z0-9_]*(?:\.[a-z_][a-z0-9_]*)+)(?![\w.]|\s*\()/g)) {
    const name = m[1] ?? "";
    const at = m.index ?? 0;
    const segs = name.split(".");
    const base = META.has(segs[segs.length - 1] ?? "") ? segs.slice(0, -1).join(".") : name;
    if (!fieldIds.has(name) && !fieldIds.has(base) && !names.has(name)) {
      errors.push({ code: "E221", message: `Unknown field \`${name}\``, span: [at, at + name.length], hint: `Did you mean: ${nearest(name, [...fieldIds]).join(", ")}` });
    }
  }
  if (errors.length > 0) return { ok: false, errors };
  const norm = text.replace(/\s+/g, " ").trim();
  const hash = `${shortHash(norm)}${shortHash(`${norm}|squant.fields.v1|squant.functions.v1`)}`;
  return { ok: true, query_hash: hash, explain: `-- demo plan (query_hash ${hash})\n${split.stages.map((s) => `${s.keyword} ${s.body}`).join("\n")}` };
}

/** `select` items as [alias, expression]. */
function selectItems(text: string): [string, string][] {
  const out: [string, string][] = [];
  for (const s of splitStages(text).stages.filter((x) => x.keyword === "select")) {
    let depth = 0;
    let cur = "";
    const parts: string[] = [];
    for (const ch of s.body) {
      if (ch === "(") depth += 1;
      if (ch === ")") depth -= 1;
      if (ch === "," && depth === 0) {
        parts.push(cur);
        cur = "";
      } else cur += ch;
    }
    parts.push(cur);
    for (const p of parts) {
      const m = /^\s*([a-z_][a-z0-9_]*)\s*=(?!=)\s*(.+)$/s.exec(p);
      const expr = (m?.[2] ?? p).trim();
      const alias = m?.[1] ?? expr.replace(/[^a-z0-9_]+/gi, "_").replace(/^_+|_+$/g, "").slice(0, 24);
      if (expr !== "") out.push([alias || `item${out.length + 1}`, expr]);
    }
  }
  return out;
}

/** Deterministic preview rows for a compiled query (≤ `limit`, ≤ 100). */
export function runDemo(text: string, limit: number, seed: number, asOfIso: string): ArrayBuffer {
  const rng = mulberry32(seed + Number.parseInt(shortHash(text), 16) % 1000);
  const secs = demoEquities(50, 8);
  const n = Math.max(0, Math.min(limit, 100, secs.length));
  const asOfDay = dayMs(asOfIso.slice(0, 10));
  const cols: Record<string, DemoColumn> = {
    date: dateCol(Array.from({ length: n }, () => asOfDay)),
    figi: utf8(secs.slice(0, n).map((s) => s.figi)),
  };
  for (const [alias, expr] of selectItems(text)) {
    if (/\bref\.sector\b/.test(expr)) cols[alias] = utf8(secs.slice(0, n).map((s) => s.sector));
    else if (/\bref\.name\b/.test(expr)) cols[alias] = utf8(secs.slice(0, n).map((s) => s.name));
    else if (/\bpx\./.test(expr) && !/xs\.|ts\./.test(expr)) cols[alias] = f64(Array.from({ length: n }, () => round(20 + 180 * rng(), 2)));
    else cols[alias] = f64(Array.from({ length: n }, () => round(normal(rng), 3)));
  }
  return buildArrow(cols, { asOf: asOfIso, queryHash: shortHash(text), key: "figi" });
}
