// Arrow IPC helpers shared by renderers, the dot-app host and the demo client (Rule S3/D4: rows
// travel as Arrow; these helpers decode into plain columns for small UI-side tables).
import { type Table, tableFromIPC } from "apache-arrow";
import { META } from "../apps/contracts";

export type Cell = string | number | boolean | null;

export interface DecodedColumn {
  readonly name: string;
  /** Arrow type name, e.g. `Float64`, `Utf8`, `Dictionary<Int32, Utf8>`, `Date64<MILLISECOND>`. */
  readonly type: string;
  readonly numeric: boolean;
  readonly temporal: boolean;
  readonly values: readonly Cell[];
}

export interface DecodedTable {
  readonly rows: number;
  readonly columns: readonly DecodedColumn[];
  readonly metadata: ReadonlyMap<string, string>;
}

export function readTable(arrow: ArrayBuffer): Table {
  return tableFromIPC(new Uint8Array(arrow));
}

function toCell(v: unknown, temporal: boolean): Cell {
  if (v === null || v === undefined) return null;
  if (typeof v === "number") return Number.isFinite(v) ? v : null;
  if (typeof v === "bigint") return Number(v);
  if (typeof v === "boolean" || typeof v === "string") return v;
  if (v instanceof Date) return v.getTime();
  if (temporal && typeof (v as { valueOf(): unknown }).valueOf === "function") {
    const n = Number((v as { valueOf(): unknown }).valueOf());
    return Number.isFinite(n) ? n : null;
  }
  return String(v);
}

/** Decodes an Arrow IPC stream into plain columns (numbers, strings, booleans, epoch-ms for dates). */
export function decodeArrow(arrow: ArrayBuffer): DecodedTable {
  const t = readTable(arrow);
  const columns: DecodedColumn[] = t.schema.fields.map((f, i) => {
    const type = String(f.type);
    const temporal = /^(Date|Timestamp)/.test(type);
    const numeric = !temporal && /^(Float|Int|Uint|Decimal)/.test(type);
    const vec = t.getChildAt(i);
    const values: Cell[] = [];
    for (let r = 0; r < t.numRows; r += 1) values.push(toCell(vec?.get(r), temporal));
    return { name: f.name, type, numeric, temporal, values };
  });
  return { rows: t.numRows, columns, metadata: new Map(t.schema.metadata) };
}

export function column(t: DecodedTable, name: string): DecodedColumn | undefined {
  return t.columns.find((c) => c.name === name);
}

/** Numeric values of a column (non-numbers become NaN). */
export function numbers(t: DecodedTable, name: string): number[] {
  return (column(t, name)?.values ?? []).map((v) => (typeof v === "number" ? v : Number.NaN));
}

/** String values of a column (null → ""). */
export function strings(t: DecodedTable, name: string): string[] {
  return (column(t, name)?.values ?? []).map((v) => (v === null ? "" : String(v)));
}

/** The renderer options carried by the output (`squant.render` JSON object), or `{}`. */
export function renderOptions(meta: ReadonlyMap<string, string>): Record<string, unknown> {
  const raw = meta.get(META.render);
  if (raw === undefined) return {};
  try {
    const v: unknown = JSON.parse(raw);
    return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

/** Reads only the schema metadata and row count (cheap enough for the host's freshness/provenance). */
export function arrowInfo(arrow: ArrayBuffer): { rows: number; metadata: ReadonlyMap<string, string> } {
  const t = readTable(arrow);
  return { rows: t.numRows, metadata: new Map(t.schema.metadata) };
}
