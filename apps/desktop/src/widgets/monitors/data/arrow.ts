// Small Arrow IPC helpers of the monitors pack (DEMO fixtures and the C1 decode). Pure: no DOM.
// Nulls stay nulls: a missing number is `null` in decoded rows, never 0.
import {
  Bool,
  Field,
  Float64,
  Int64,
  makeData,
  RecordBatch,
  Schema,
  Struct,
  Table,
  tableFromIPC,
  tableToIPC,
  TimestampNanosecond,
  Uint32,
  Utf8,
  vectorFromArray,
} from "apache-arrow";
import type { Data, DataType } from "apache-arrow";

export type Cell = number | string | boolean | null;
export type Row = Record<string, Cell>;

export type ColumnSpec =
  | { readonly name: string; readonly type: "f64"; readonly values: readonly (number | null)[] }
  | { readonly name: string; readonly type: "u32"; readonly values: readonly (number | null)[] }
  | { readonly name: string; readonly type: "utf8"; readonly values: readonly (string | null)[] }
  | { readonly name: string; readonly type: "bool"; readonly values: readonly (boolean | null)[] }
  /** Epoch milliseconds in, nanoseconds on the wire (`timestamp[ns, UTC]`). */
  | { readonly name: string; readonly type: "ts_ns"; readonly values: readonly (number | null)[] }
  | { readonly name: string; readonly type: "i64"; readonly values: readonly (number | null)[] };

function bigintData(type: DataType, values: readonly (number | null)[], scale: bigint): Data {
  const length = values.length;
  const data = new BigInt64Array(length);
  const bitmap = new Uint8Array((length + 7) >> 3);
  let nulls = 0;
  values.forEach((v, i) => {
    if (v === null || !Number.isFinite(v)) {
      nulls += 1;
      return;
    }
    data[i] = BigInt(Math.round(v)) * scale;
    bitmap[i >> 3] = (bitmap[i >> 3] ?? 0) | (1 << (i & 7));
  });
  return makeData({ type, length, nullCount: nulls, data, ...(nulls > 0 ? { nullBitmap: bitmap } : {}) } as never);
}

function columnData(c: ColumnSpec): { field: Field; data: Data } {
  switch (c.type) {
    case "f64":
      return { field: new Field(c.name, new Float64(), true), data: vectorFromArray([...c.values], new Float64()).data[0] as Data };
    case "u32":
      return { field: new Field(c.name, new Uint32(), true), data: vectorFromArray([...c.values], new Uint32()).data[0] as Data };
    case "utf8":
      return { field: new Field(c.name, new Utf8(), true), data: vectorFromArray([...c.values], new Utf8()).data[0] as Data };
    case "bool":
      return { field: new Field(c.name, new Bool(), true), data: vectorFromArray([...c.values], new Bool()).data[0] as Data };
    case "ts_ns": {
      const type = new TimestampNanosecond("UTC");
      return { field: new Field(c.name, type, true), data: bigintData(type, c.values, 1_000_000n) };
    }
    case "i64": {
      const type = new Int64();
      return { field: new Field(c.name, type, true), data: bigintData(type, c.values, 1n) };
    }
  }
}

/** One Arrow IPC stream from equal-length columns, with optional schema metadata. */
export function encodeTable(columns: readonly ColumnSpec[], metadata: Readonly<Record<string, string>> = {}): ArrayBuffer {
  const length = columns[0]?.values.length ?? 0;
  for (const c of columns) {
    if (c.values.length !== length) throw new RangeError(`arrow: column ${c.name} has ${c.values.length} values, expected ${length}`);
  }
  const parts = columns.map(columnData);
  const fields = parts.map((p) => p.field);
  const struct = makeData({ type: new Struct(fields), length, nullCount: 0, children: parts.map((p) => p.data) });
  const schema = new Schema(fields, new Map(Object.entries(metadata)));
  const table = new Table([new RecordBatch(schema, struct)]);
  const bytes = tableToIPC(table, "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

function cell(v: unknown): Cell {
  if (v === null || v === undefined) return null;
  if (typeof v === "bigint") return Number(v);
  if (typeof v === "number") return Number.isFinite(v) ? v : null;
  if (typeof v === "string" || typeof v === "boolean") return v;
  return null;
}

/** Decoded rows (≤ a few thousand), plus the schema metadata. An empty buffer decodes to no rows. */
export function decodeTable(buffer: ArrayBuffer): { readonly rows: Row[]; readonly metadata: ReadonlyMap<string, string> } {
  if (buffer.byteLength === 0) return { rows: [], metadata: new Map() };
  const table = tableFromIPC(new Uint8Array(buffer));
  const names = table.schema.fields.map((f) => f.name);
  const vectors = names.map((n) => table.getChild(n));
  const rows: Row[] = [];
  for (let i = 0; i < table.numRows; i++) {
    const row: Row = {};
    names.forEach((n, c) => {
      row[n] = cell(vectors[c]?.get(i));
    });
    rows.push(row);
  }
  return { rows, metadata: table.schema.metadata };
}

export const num = (v: Cell | undefined): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
export const str = (v: Cell | undefined): string | null => (typeof v === "string" ? v : null);
