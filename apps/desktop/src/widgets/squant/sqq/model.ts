// SQQ Builder model: the stage-card state, its SQQ text emitter and a tolerant text → state loader
// (SPEC-0016 §4.10, SPEC-0015 §4.6.1). Pure and DOM-free. Universe constructor signatures come from
// the registry (`namespace = "universe"` entries); only grammar keywords are literal here.
import type { FnParam } from "../shared/dto";

export type SetOp = "+" | "&" | "-";

export interface UniverseTerm {
  op: SetOp;
  ctor: string;
  /** Argument text per parameter name, as typed (identifiers without quotes). */
  args: Record<string, string>;
}

export interface NamedExpr {
  alias: string;
  expr: string;
}

export interface BuilderState {
  universe: UniverseTerm[];
  /** Unparsed universe expression (kept verbatim) or null. */
  universeRaw: string | null;
  lets: NamedExpr[];
  wheres: string[];
  selects: NamedExpr[];
  groupBy: NamedExpr[];
  dates: { range: string; freq: string; fill: string };
  /** `instant` "" = no `as_of` stage (E301). */
  asOf: { instant: string; pit: string; adjust: string; currency: string };
  order: { expr: string; dir: string };
  limit: string;
  shape: string;
  options: { key: string; value: string }[];
  /** Stages the loader could not map to a card, kept verbatim. */
  raw: string[];
}

/** Universe constructor name → its registry parameters. */
export type UniverseSigs = ReadonlyMap<string, readonly FnParam[]>;

export function emptyState(asOf: string): BuilderState {
  return {
    universe: [],
    universeRaw: null,
    lets: [],
    wheres: [],
    selects: [],
    groupBy: [],
    dates: { range: "", freq: "", fill: "" },
    asOf: { instant: asOf, pit: "", adjust: "", currency: "" },
    order: { expr: "", dir: "" },
    limit: "",
    shape: "",
    options: [],
    raw: [],
  };
}

export function cloneState(s: BuilderState): BuilderState {
  return {
    ...s,
    universe: s.universe.map((t) => ({ ...t, args: { ...t.args } })),
    lets: s.lets.map((x) => ({ ...x })),
    wheres: [...s.wheres],
    selects: s.selects.map((x) => ({ ...x })),
    groupBy: s.groupBy.map((x) => ({ ...x })),
    dates: { ...s.dates },
    asOf: { ...s.asOf },
    order: { ...s.order },
    options: s.options.map((x) => ({ ...x })),
    raw: [...s.raw],
  };
}

// ---- Literals ----

export const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;
/** Canonical identifier literal bodies (Rule D1): prefixed FIGI/LEI/ODI/IDX/PORT. */
export const CANONICAL_ID = /^(FIGI|LEI|ODI|IDX|PORT):\S+$/;

export function quote(v: string): string {
  return `"${v.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
}

/** The body of a single string literal, or undefined. */
export function unquote(v: string): string | undefined {
  const m = /^"((?:[^"\\]|\\.)*)"$/.exec(v.trim());
  return m === null ? undefined : (m[1] ?? "").replace(/\\(.)/g, "$1");
}

/** Collapses whitespace runs outside string literals. */
export function squash(s: string): string {
  let out = "";
  let inStr = false;
  let pendingSpace = false;
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i] ?? "";
    if (inStr) {
      out += ch;
      if (ch === "\\") {
        out += s[i + 1] ?? "";
        i += 1;
      } else if (ch === '"') inStr = false;
      continue;
    }
    if (/\s/.test(ch)) {
      pendingSpace = out !== "";
      continue;
    }
    if (pendingSpace) out += " ";
    pendingSpace = false;
    if (ch === '"') inStr = true;
    out += ch;
  }
  return out;
}

/** Splits at top-level occurrences of `sep` (outside strings and parentheses). */
export function splitTop(s: string, sep: string): { text: string; start: number }[] {
  const out: { text: string; start: number }[] = [];
  let depth = 0;
  let inStr = false;
  let from = 0;
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i];
    if (inStr) {
      if (ch === "\\") i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "(") depth += 1;
    else if (ch === ")") depth -= 1;
    else if (ch === sep && depth === 0) {
      out.push({ text: s.slice(from, i), start: from });
      from = i + 1;
    }
  }
  out.push({ text: s.slice(from), start: from });
  return out;
}

// ---- Emitter ----

const lit = (x: string): string => (unquote(x) !== undefined ? x : quote(x));

/**
 * Parameter type → how its text is written. A `string` param is a string literal: typed text is
 * quoted. Several comma-separated canonical ids become several literals (a positional list such as
 * `ids(…)`); a named `string` with several values becomes a tuple (`country = ("BRA", "MEX")`).
 * Every other type (including unknown ones) is written as typed.
 */
function emitArg(p: FnParam, raw: string, named: boolean): string {
  const v = raw.trim();
  if (p.type !== "string") return v;
  if (unquote(v) !== undefined) return v;
  const parts = v
    .split(named ? "," : /[\s,]+/)
    .map((x) => x.trim())
    .filter((x) => x !== "");
  if (named) return parts.length > 1 ? `(${parts.map(lit).join(", ")})` : lit(parts[0] ?? "");
  return parts.length > 1 && parts.every((x) => CANONICAL_ID.test(unquote(x) ?? x)) ? parts.map(lit).join(", ") : lit(v);
}

export function emitTerm(t: UniverseTerm, sigs: UniverseSigs): string {
  const params = sigs.get(t.ctor);
  if (params === undefined) {
    const named = Object.entries(t.args).filter(([, v]) => v.trim() !== "");
    return `${t.ctor}(${named.map(([k, v]) => `${k} = ${v.trim()}`).join(", ")})`;
  }
  const args: string[] = [];
  for (const p of params) {
    const v = t.args[p.name] ?? "";
    if (p.required) args.push(v.trim() === "" && p.type === "string" ? '""' : emitArg(p, v, false));
    else if (v.trim() !== "") args.push(`${p.name} = ${emitArg(p, v, true)}`);
  }
  return `${t.ctor}(${args.filter((a) => a !== "").join(", ")})`;
}

export function emitUniverse(s: BuilderState, sigs: UniverseSigs): string {
  if (s.universeRaw !== null) return s.universeRaw;
  return s.universe.map((t, i) => (i === 0 ? emitTerm(t, sigs) : `${t.op} ${emitTerm(t, sigs)}`)).join(" ");
}

const item = (x: NamedExpr): string => (x.alias.trim() !== "" ? `${x.alias.trim()} = ${squash(x.expr)}` : squash(x.expr));

/** Stage texts in pipeline order (each without the leading `|`). */
export function emitStages(s: BuilderState, sigs: UniverseSigs): string[] {
  const out: string[] = [];
  const u = emitUniverse(s, sigs);
  if (u.trim() !== "") out.push(`universe ${u}`);
  for (const l of s.lets) if (l.alias.trim() !== "" && l.expr.trim() !== "") out.push(`let ${l.alias.trim()} = ${squash(l.expr)}`);
  for (const w of s.wheres) if (w.trim() !== "") out.push(`where ${squash(w)}`);
  const sel = s.selects.filter((x) => x.expr.trim() !== "");
  if (sel.length > 0) out.push(`select ${sel.map(item).join(", ")}`);
  const grp = s.groupBy.filter((x) => x.expr.trim() !== "");
  if (grp.length > 0) out.push(`group by ${grp.map(item).join(", ")}`);
  if (s.dates.range.trim() !== "") {
    out.push(`dates ${s.dates.range.trim()}${s.dates.freq !== "" ? ` freq ${s.dates.freq}` : ""}${s.dates.fill.trim() !== "" ? ` fill ${s.dates.fill.trim()}` : ""}`);
  }
  if (s.asOf.instant.trim() !== "") {
    const a = s.asOf;
    out.push(`as_of ${a.instant.trim()}${a.pit !== "" ? ` pit ${a.pit}` : ""}${a.adjust !== "" ? ` adjust ${a.adjust}` : ""}${a.currency.trim() !== "" ? ` currency ${unquote(a.currency) !== undefined ? a.currency.trim() : quote(a.currency.trim())}` : ""}`);
  }
  if (s.order.expr.trim() !== "") out.push(`order ${squash(s.order.expr)}${s.order.dir !== "" ? ` ${s.order.dir}` : ""}`);
  if (s.limit.trim() !== "") out.push(`limit ${s.limit.trim()}`);
  if (s.shape !== "") out.push(`shape ${s.shape}`);
  const opts = s.options.filter((o) => o.value !== "");
  if (opts.length > 0) out.push(`options ${opts.map((o) => `${o.key} = ${o.value}`).join(", ")}`);
  for (const r of s.raw) if (r.trim() !== "") out.push(r.trim());
  return out;
}

/** The emitted SQQ text: one stage per line, continuation lines start with `| `. */
export function emitSqq(s: BuilderState, sigs: UniverseSigs): string {
  return emitStages(s, sigs).join("\n| ");
}

/** True when the state carries a usable `as_of` (Rule D3: required to insert or save). */
export function hasValidAsOf(s: BuilderState): boolean {
  return RFC3339.test(s.asOf.instant.trim());
}

// ---- Loader ----

const SINGLE = new Set(["universe", "group by", "dates", "as_of", "order", "limit", "shape", "options"]);
const ALIASED = /^([a-z_][a-z0-9_]*)\s*=(?!=)\s*([\s\S]+)$/;

function parseNamed(body: string): NamedExpr[] {
  return splitTop(body, ",")
    .map((p) => p.text.trim())
    .filter((p) => p !== "")
    .map((p) => {
      const m = ALIASED.exec(p);
      return m !== null ? { alias: m[1] ?? "", expr: squash(m[2] ?? "") } : { alias: "", expr: squash(p) };
    });
}

/** Splits a universe expression into set-operator separated terms (top level only). */
function splitSetOps(s: string): { op: SetOp; text: string }[] {
  const out: { op: SetOp; text: string }[] = [];
  let depth = 0;
  let inStr = false;
  let from = 0;
  let op: SetOp = "+";
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i] ?? "";
    if (inStr) {
      if (ch === "\\") i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "(") depth += 1;
    else if (ch === ")") depth -= 1;
    else if (depth === 0 && (ch === "+" || ch === "&" || ch === "-")) {
      out.push({ op, text: s.slice(from, i).trim() });
      op = ch;
      from = i + 1;
    }
  }
  out.push({ op, text: s.slice(from).trim() });
  return out;
}

function parseArgValue(p: FnParam, v: string): string | undefined {
  const t = v.trim();
  if (p.type !== "string") return squash(t);
  // One literal, a list of literals, or a tuple of literals → their texts, comma-separated.
  const inner = /^\(([\s\S]*)\)$/.exec(t)?.[1];
  const parts = (inner !== undefined ? splitTop(inner, ",") : splitTop(t, ",")).map((x) => unquote(x.text.trim()));
  return parts.length > 0 && parts.every((x) => x !== undefined) ? parts.join(", ") : undefined;
}

export function parseTerm(text: string, sigs: UniverseSigs): Omit<UniverseTerm, "op"> | undefined {
  const m = /^([a-z_][a-z0-9_]*)\s*\(([\s\S]*)\)$/.exec(text.trim());
  if (m === null) return undefined;
  const ctor = m[1] ?? "";
  const inner = m[2] ?? "";
  const params = sigs.get(ctor);
  if (params === undefined) return undefined;
  // The outer parentheses must enclose the whole argument list (`f(a) + g(b)` is not one term).
  if (!balanced(inner)) return undefined;
  const args: Record<string, string> = {};
  const positional = params.filter((p) => p.required);
  let pi = 0;
  const parts = inner.trim() === "" ? [] : splitTop(inner, ",").map((x) => x.text.trim());
  for (let k = 0; k < parts.length; k += 1) {
    const part = parts[k] ?? "";
    const named = /^([a-z_][a-z0-9_]*)\s*=(?!=)\s*([\s\S]+)$/.exec(part);
    if (named !== null && params.some((p) => p.name === named[1])) {
      const p = params.find((x) => x.name === named[1]) as FnParam;
      const v = parseArgValue(p, named[2] ?? "");
      if (v === undefined) return undefined;
      args[p.name] = v;
      continue;
    }
    const p = positional[pi];
    if (p === undefined) return undefined;
    // The last positional `string` param takes the literals that follow it (`ids("FIGI:A", "FIGI:B")`),
    // up to the first named argument.
    let end = k + 1;
    while (end < parts.length && /^"/.test(parts[end] ?? "")) end += 1;
    if (p.type === "string" && pi === positional.length - 1 && end > k + 1) {
      const v = parseArgValue(p, parts.slice(k, end).join(", "));
      if (v === undefined) return undefined;
      args[p.name] = v;
      k = end - 1;
      pi += 1;
      continue;
    }
    const v = parseArgValue(p, part);
    if (v === undefined) return undefined;
    args[p.name] = v;
    pi += 1;
  }
  return { ctor, args };
}

function balanced(s: string): boolean {
  let depth = 0;
  let inStr = false;
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i];
    if (inStr) {
      if (ch === "\\") i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "(") depth += 1;
    else if (ch === ")") {
      depth -= 1;
      if (depth < 0) return false;
    }
  }
  return depth === 0 && !inStr;
}

function parseUniverse(body: string, sigs: UniverseSigs): UniverseTerm[] | undefined {
  const parts = splitSetOps(body);
  const terms: UniverseTerm[] = [];
  for (const p of parts) {
    const t = parseTerm(p.text, sigs);
    if (t === undefined) return undefined;
    terms.push({ op: p.op, ...t });
  }
  return terms;
}

function parseDates(body: string): BuilderState["dates"] | undefined {
  const toks = body.trim().split(/\s+/);
  const range = toks[0] ?? "";
  if (range === "") return undefined;
  const out = { range, freq: "", fill: "" };
  for (let i = 1; i < toks.length; i += 2) {
    const k = toks[i];
    const v = toks[i + 1] ?? "";
    if (k === "freq" && /^[DWMQY]$/.test(v)) out.freq = v;
    else if (k === "fill" && /^(none|prev(\(\d+\))?)$/.test(v)) out.fill = v;
    else return undefined;
  }
  return out;
}

function parseAsOf(body: string): BuilderState["asOf"] | undefined {
  const toks = body.trim().match(/"(?:[^"\\]|\\.)*"|\S+/g) ?? [];
  const instant = toks[0];
  if (instant === undefined) return undefined;
  const out = { instant, pit: "", adjust: "", currency: "" };
  for (let i = 1; i < toks.length; i += 2) {
    const k = toks[i];
    const v = toks[i + 1] ?? "";
    if (k === "pit" && (v === "rolling" || v === "fixed")) out.pit = v;
    else if (k === "adjust" && /^(raw|split_adjusted|total_return)$/.test(v)) out.adjust = v;
    else if (k === "currency" && unquote(v) !== undefined) out.currency = unquote(v) ?? "";
    else return undefined;
  }
  return out;
}

/** Splits a query into top-level stages with their keyword ("group by" for grouping). */
export function splitStages(text: string): { keyword: string; body: string; text: string }[] {
  return splitTop(text, "|")
    .map((p) => p.text.trim())
    .filter((t) => t !== "")
    .map((t) => {
      const g = /^group\s+by\b/.exec(t);
      const kw = g !== null ? "group by" : (/^[a-z_]+/.exec(t)?.[0] ?? "");
      return { keyword: kw, body: t.slice(g !== null ? g[0].length : kw.length).trim(), text: squash(t) };
    });
}

/** Parses SQQ text into Builder state; anything that does not fit a card is kept as a raw stage. */
export function parseSqq(text: string, sigs: UniverseSigs): BuilderState {
  const s = emptyState("");
  const seen = new Set<string>();
  for (const st of splitStages(text)) {
    const keep = (): void => {
      s.raw.push(st.text);
    };
    if (SINGLE.has(st.keyword) && seen.has(st.keyword)) {
      keep();
      continue;
    }
    switch (st.keyword) {
      case "universe": {
        const terms = parseUniverse(st.body, sigs);
        if (terms !== undefined && terms.length > 0) s.universe = terms;
        else s.universeRaw = squash(st.body);
        break;
      }
      case "let": {
        const m = ALIASED.exec(st.body);
        if (m === null) keep();
        else s.lets.push({ alias: m[1] ?? "", expr: squash(m[2] ?? "") });
        break;
      }
      case "where":
        if (st.body === "") keep();
        else s.wheres.push(squash(st.body));
        break;
      case "select":
        s.selects.push(...parseNamed(st.body));
        break;
      case "group by":
        s.groupBy = parseNamed(st.body);
        break;
      case "dates": {
        const d = parseDates(st.body);
        if (d === undefined) keep();
        else s.dates = d;
        break;
      }
      case "as_of": {
        const a = parseAsOf(st.body);
        if (a === undefined) keep();
        else s.asOf = a;
        break;
      }
      case "order": {
        const m = /^([\s\S]*?)(?:\s+(asc|desc))?$/.exec(st.body);
        if (m === null || (m[1] ?? "").trim() === "") keep();
        else s.order = { expr: squash(m[1] ?? ""), dir: m[2] ?? "" };
        break;
      }
      case "limit":
        if (/^\d+$/.test(st.body)) s.limit = st.body;
        else keep();
        break;
      case "shape":
        if (st.body === "long" || st.body === "wide") s.shape = st.body;
        else keep();
        break;
      case "options": {
        const opts = splitTop(st.body, ",").map((p) => /^\s*([a-z_]+)\s*=\s*([a-z_]+)\s*$/.exec(p.text));
        if (opts.some((o) => o === null)) keep();
        else s.options = opts.map((o) => ({ key: o?.[1] ?? "", value: o?.[2] ?? "" }));
        break;
      }
      default:
        keep();
        continue;
    }
    seen.add(st.keyword);
  }
  return s;
}

// ---- Errors & wrapping ----

/** Converts a UTF-8 byte offset of `text` into a string index. */
export function byteToIndex(text: string, byte: number): number {
  if (byte <= 0) return 0;
  let bytes = 0;
  for (let i = 0; i < text.length; i += 1) {
    if (bytes >= byte) return i;
    const c = text.codePointAt(i) ?? 0;
    bytes += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    if (c >= 0x10000) i += 1;
  }
  return text.length;
}

/** True when `sqq` is a complete query rather than a bare expression. */
export function isFullQuery(sqq: string): boolean {
  return /^\s*(universe|let|where|select|group|dates|as_of|order|limit|shape|options)\b/.test(sqq) && /\|/.test(sqq);
}

/** Wraps a bare expression into a complete query; complete queries are returned unchanged. */
export function wrapExpression(sqq: string, asOf: string, universe: string): string {
  if (isFullQuery(sqq)) return sqq;
  return `universe ${universe}\n| select x = ${sqq.trim()}\n| as_of ${asOf}`;
}
