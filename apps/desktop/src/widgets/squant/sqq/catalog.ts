// Registry / field catalog / dataset access for the SQQ panels. Everything comes from the
// `catalog.functions`, `catalog.fields` and `catalog.datasets` responses (SPEC-0016 §4.10): no
// function or field name is known to this code. One load per client, shared by Builder and Reference.
import type { DatasetInfo, FieldEntry, FieldsCatalog, FnParam, FunctionEntry, FunctionsRegistry } from "../shared/dto";
import type { SquantClient } from "../shared/squant-client";
import type { UniverseSigs } from "./model";

/** Registry namespaces that are not expression functions (grammar constructs). */
const STRUCTURAL = new Set(["universe", "stage", "option", "meta"]);
/** Preferred picker order of expression namespaces; others follow alphabetically. */
const NS_ORDER = ["ts", "xs", "scalar", "string", "date", "lookup"];

export interface SqqCatalog {
  readonly functions: readonly FunctionEntry[];
  readonly fields: readonly FieldEntry[];
  readonly datasets: readonly DatasetInfo[];
  readonly fnByName: ReadonlyMap<string, FunctionEntry>;
  readonly fieldById: ReadonlyMap<string, FieldEntry>;
  readonly datasetById: ReadonlyMap<string, DatasetInfo>;
  /** Universe constructors in registry order with their parameters. */
  readonly universeSigs: UniverseSigs;
  /** Expression functions grouped by namespace (picker order). */
  readonly fnGroups: readonly { readonly namespace: string; readonly entries: readonly FunctionEntry[] }[];
  /** Fields grouped by namespace (first id segment), alphabetical. */
  readonly fieldGroups: readonly { readonly namespace: string; readonly entries: readonly FieldEntry[] }[];
  /** `options` keys (registry `option` namespace) with their value choices. */
  readonly options: readonly { readonly key: string; readonly entry: FunctionEntry; readonly choices: readonly string[]; readonly def: string | null }[];
  /** A universe expression for wrapping bare examples (from the registry's own full examples). */
  readonly sampleUniverse: string;
}

/** Field catalog `enum(a|b|c)` → ["a", "b", "c"], otherwise []. */
export function enumChoices(type: string): string[] {
  const m = /^enum\((.*)\)$/.exec(type);
  return m === null ? [] : (m[1] ?? "").split("|").filter((x) => x !== "");
}

/**
 * Allowed values of a registry `word` / `reducer` param. `squant.functions.v1` has no choice field
 * (SPEC-0015 §4.5.2, A1.1): the values lead the param's doc ("keep | drop_any: …", "avg, sum, …").
 * Nothing recognisable → [] (the Builder then shows a free-text input).
 */
export function docChoices(doc: string): string[] {
  const m = /^\s*([A-Za-z0-9_]+(?:\s*[|,]\s*[A-Za-z0-9_]+)+)(?=\s*(?:[:.(]|$))/.exec(doc);
  return m === null ? [] : (m[1] ?? "").split(/[|,]/).map((x) => x.trim()).filter((x) => x !== "");
}

/** Choices of a registry param: only `word` and `reducer` params enumerate values (in their doc). */
export function paramChoices(p: FnParam): string[] {
  return p.type === "word" || p.type === "reducer" ? docChoices(p.doc) : [];
}

export function isExpressionFn(e: FunctionEntry): boolean {
  return !STRUCTURAL.has(e.namespace);
}

export function fieldNamespace(id: string): string {
  // Function-like fields (`macro(...)`, `kpi(...)`) have no dot: they are their own namespace.
  return id.split(".")[0] ?? id;
}

function nsRank(ns: string): number {
  const i = NS_ORDER.indexOf(ns);
  return i < 0 ? NS_ORDER.length : i;
}

export function buildCatalog(reg: FunctionsRegistry, cat: FieldsCatalog, datasets: readonly DatasetInfo[]): SqqCatalog {
  const functions = reg.entries;
  const fields = cat.fields;
  const fnByName = new Map(functions.map((e) => [e.name, e]));
  const fieldById = new Map(fields.map((f) => [f.id, f]));
  const datasetById = new Map(datasets.map((d) => [d.id, d]));
  const universeSigs = new Map<string, readonly FnParam[]>(functions.filter((e) => e.namespace === "universe").map((e) => [e.name, e.params]));
  const groups = new Map<string, FunctionEntry[]>();
  for (const e of functions) {
    if (!isExpressionFn(e)) continue;
    const list = groups.get(e.namespace);
    if (list === undefined) groups.set(e.namespace, [e]);
    else list.push(e);
  }
  const fnGroups = [...groups.entries()]
    .sort(([a], [b]) => nsRank(a) - nsRank(b) || (a < b ? -1 : 1))
    .map(([namespace, entries]) => ({ namespace, entries }));
  const fGroups = new Map<string, FieldEntry[]>();
  for (const f of fields) {
    const ns = fieldNamespace(f.id);
    const list = fGroups.get(ns);
    if (list === undefined) fGroups.set(ns, [f]);
    else list.push(f);
  }
  const fieldGroups = [...fGroups.entries()].sort(([a], [b]) => (a < b ? -1 : 1)).map(([namespace, entries]) => ({ namespace, entries }));
  const options = functions
    .filter((e) => e.namespace === "option")
    .map((entry) => {
      const p = entry.params[0];
      // The values sit in the param's doc, or (as the registry writes it) in the entry's own doc.
      const choices = p === undefined ? [] : paramChoices(p).length > 0 ? paramChoices(p) : p.type === "word" ? docChoices(entry.doc) : [];
      return { key: entry.name.replace(/^[a-z_]+\./, ""), entry, choices, def: p?.default ?? null };
    });
  let sampleUniverse = "";
  for (const e of functions)
    for (const x of e.examples) {
      const m = /^\s*universe\s+([a-z_]+\("[^"]*"\))\s*\|/.exec(x.sqq);
      if (sampleUniverse === "" && m !== null) sampleUniverse = m[1] ?? "";
    }
  return { functions, fields, datasets, fnByName, fieldById, datasetById, universeSigs, fnGroups, fieldGroups, options, sampleUniverse };
}

const cache = new WeakMap<SquantClient, Promise<SqqCatalog>>();

/** Loads (once per client) the registry, the field catalog and the dataset list. */
export function loadSqqCatalog(client: SquantClient): Promise<SqqCatalog> {
  let p = cache.get(client);
  if (p === undefined) {
    p = Promise.all([
      client.control<FunctionsRegistry>("catalog.functions", {}),
      client.control<FieldsCatalog>("catalog.fields", {}),
      client.control<readonly DatasetInfo[]>("catalog.datasets", {}),
    ]).then(([f, c, d]) => buildCatalog(f, c, d));
    p.catch(() => cache.delete(client));
    cache.set(client, p);
  }
  return p;
}

/** Human signature: `ts.avg(x: num, w: window [, min_obs: int = 1]) → f64`. */
export function signature(e: FunctionEntry): string {
  const req = e.params.filter((p) => p.required).map((p) => `${p.name}: ${p.type}`);
  const opt = e.params.filter((p) => !p.required).map((p) => `${p.name}: ${p.type}${p.default !== null ? ` = ${p.default}` : ""}`);
  const args = req.join(", ") + (opt.length > 0 ? `${req.length > 0 ? " " : ""}[${req.length > 0 ? ", " : ""}${opt.join(", ")}]` : "");
  if (e.namespace === "meta") return `<field>${e.name} → ${e.returns}`;
  if (e.namespace === "stage" || e.namespace === "option") return `${e.name} ${args} → ${e.returns}`;
  return `${e.name}(${args}) → ${e.returns}`;
}

/** A field call signature: `fa.revenue(period = LTM, offset = 0, …)`. */
export function fieldSignature(f: FieldEntry): string {
  if (f.params.length === 0) return f.id;
  return `${f.id}(${f.params.map((p) => (p.default !== null ? `${p.name} = ${p.default}` : p.name)).join(", ")})`;
}
