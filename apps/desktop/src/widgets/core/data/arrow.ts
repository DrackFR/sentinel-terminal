// Deterministic Arrow IPC helpers for DEMO fixtures and small reference datasets (SPEC-0008 §4.6).
// Pure: no DOM. Missing values are Arrow nulls on the wire, NaN in typed arrays, null in objects.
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
  Type,
  Uint16,
  Uint32,
  Uint8,
  Utf8,
} from "apache-arrow";
import type { Data, DataType, Table as ArrowTable } from "apache-arrow";
import type { Bars } from "../chart/core/types";
import { allocBars } from "../chart/core/types";

export type ColumnType = "f64" | "utf8" | "i64" | "u8" | "u16" | "u32" | "bool";

export interface ColumnDef {
  readonly name: string;
  readonly type: ColumnType;
  readonly nullable: boolean;
}

/** Column values by type. For `f64`, both `null` and `NaN` encode as an Arrow null. */
export type ColumnValues =
  | { readonly type: "f64"; readonly values: ArrayLike<number | null> }
  | { readonly type: "utf8"; readonly values: ArrayLike<string | null> }
  | { readonly type: "i64"; readonly values: ArrayLike<bigint | null> }
  | { readonly type: "u8" | "u16" | "u32"; readonly values: ArrayLike<number | null> }
  | { readonly type: "bool"; readonly values: ArrayLike<boolean | null> };

export interface ColumnInput {
  readonly name: string;
  readonly nullable: boolean;
  readonly col: ColumnValues;
}

export type CellValue = number | string | boolean | null;
export type PlainRow = Record<string, CellValue>;

/** Plain-object decoding is reserved for small reference data (S3/D4). */
export const MAX_OBJECT_ROWS = 1000;

function arrowType(type: ColumnType): DataType {
  switch (type) {
    case "f64":
      return new Float64();
    case "utf8":
      return new Utf8();
    case "i64":
      return new Int64();
    case "u8":
      return new Uint8();
    case "u16":
      return new Uint16();
    case "u32":
      return new Uint32();
    case "bool":
      return new Bool();
  }
}

function isMissing(v: unknown): boolean {
  return v === null || v === undefined || (typeof v === "number" && Number.isNaN(v));
}

function validity(name: string, nullable: boolean, length: number, values: ArrayLike<unknown>): { bitmap: Uint8Array | undefined; nulls: number } {
  const bitmap = new Uint8Array((length + 7) >> 3);
  let nulls = 0;
  for (let i = 0; i < length; i++) {
    if (isMissing(values[i])) {
      nulls++;
    } else {
      bitmap[i >> 3] = (bitmap[i >> 3] ?? 0) | (1 << (i & 7));
    }
  }
  if (nulls > 0 && !nullable) throw new RangeError(`arrow: non-nullable column ${name} has ${nulls} null(s)`);
  return { bitmap: nulls > 0 ? bitmap : undefined, nulls };
}

function columnData(input: ColumnInput, length: number): Data {
  const { name, nullable, col } = input;
  if (col.values.length !== length) throw new RangeError(`arrow: column ${name} has ${col.values.length} values, expected ${length}`);
  const { bitmap, nulls } = validity(name, nullable, length, col.values);
  const base = { length, nullCount: nulls, ...(bitmap === undefined ? {} : { nullBitmap: bitmap }) };
  switch (col.type) {
    case "f64": {
      const data = new Float64Array(length);
      for (let i = 0; i < length; i++) {
        const v = col.values[i];
        data[i] = v === null || v === undefined ? Number.NaN : v;
      }
      return makeData({ type: new Float64(), data, ...base });
    }
    case "i64": {
      const data = new BigInt64Array(length);
      for (let i = 0; i < length; i++) data[i] = col.values[i] ?? 0n;
      return makeData({ type: new Int64(), data, ...base });
    }
    case "u8":
    case "u16":
    case "u32": {
      // Null slots hold an unread placeholder; the validity bitmap marks them missing.
      const fill = <A extends Uint8Array | Uint16Array | Uint32Array>(data: A): A => {
        for (let i = 0; i < length; i++) data[i] = col.values[i] ?? 0;
        return data;
      };
      if (col.type === "u8") return makeData({ type: new Uint8(), data: fill(new Uint8Array(length)), ...base });
      if (col.type === "u16") return makeData({ type: new Uint16(), data: fill(new Uint16Array(length)), ...base });
      return makeData({ type: new Uint32(), data: fill(new Uint32Array(length)), ...base });
    }
    case "bool": {
      const data = new Uint8Array((length + 7) >> 3);
      for (let i = 0; i < length; i++) if (col.values[i] === true) data[i >> 3] = (data[i >> 3] ?? 0) | (1 << (i & 7));
      return makeData({ type: new Bool(), data, ...base });
    }
    case "utf8": {
      const enc = new TextEncoder();
      const parts: Uint8Array[] = [];
      const offsets = new Int32Array(length + 1);
      let total = 0;
      for (let i = 0; i < length; i++) {
        const v = col.values[i];
        if (v !== null && v !== undefined) {
          const b = enc.encode(v);
          parts.push(b);
          total += b.length;
        }
        offsets[i + 1] = total;
      }
      const data = new Uint8Array(total);
      let at = 0;
      for (const p of parts) {
        data.set(p, at);
        at += p.length;
      }
      return makeData({ type: new Utf8(), valueOffsets: offsets, data, ...base });
    }
  }
}

/** Encode columns of equal length into one Arrow IPC stream. Byte-identical for equal inputs. */
export function encodeColumns(columns: readonly ColumnInput[], length: number): ArrayBuffer {
  const fields = columns.map((c) => new Field(c.name, arrowType(c.col.type), c.nullable));
  const children = columns.map((c) => columnData(c, length));
  const schema = new Schema(fields);
  const struct = makeData({ type: new Struct(fields), length, nullCount: 0, children });
  const table = new Table([new RecordBatch(schema, struct)]);
  const bytes = tableToIPC(table, "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

/** Encode plain rows against a column list (small reference datasets). */
export function encodeRows(defs: readonly ColumnDef[], rows: readonly Readonly<Record<string, CellValue | bigint | undefined>>[]): ArrayBuffer {
  const columns = defs.map((d): ColumnInput => {
    const pick = <T>(): (T | null)[] => rows.map((r) => (r[d.name] ?? null) as T | null);
    switch (d.type) {
      case "f64":
      case "u8":
      case "u16":
      case "u32":
        return { name: d.name, nullable: d.nullable, col: { type: d.type, values: pick<number>() } };
      case "utf8":
        return { name: d.name, nullable: d.nullable, col: { type: "utf8", values: pick<string>() } };
      case "i64":
        return { name: d.name, nullable: d.nullable, col: { type: "i64", values: pick<bigint>() } };
      case "bool":
        return { name: d.name, nullable: d.nullable, col: { type: "bool", values: pick<boolean>() } };
    }
  });
  return encodeColumns(columns, rows.length);
}

function columnTypeOf(type: DataType): ColumnType | "other" {
  switch (type.typeId) {
    case Type.Float:
      return (type as Float64).precision === 2 ? "f64" : "other";
    case Type.Utf8:
      return "utf8";
    case Type.Bool:
      return "bool";
    case Type.Int: {
      const t = type as unknown as { readonly isSigned: boolean; readonly bitWidth: number };
      if (t.isSigned) return t.bitWidth === 64 ? "i64" : "other";
      return t.bitWidth === 8 ? "u8" : t.bitWidth === 16 ? "u16" : t.bitWidth === 32 ? "u32" : "other";
    }
    default:
      return "other";
  }
}

function readTable(buffer: ArrayBuffer): Table | null {
  if (buffer.byteLength === 0) return null;
  return tableFromIPC(new Uint8Array(buffer));
}

/** The schema of an Arrow IPC buffer as column defs (empty for a 0-byte buffer). */
export function readSchema(buffer: ArrayBuffer): { readonly name: string; readonly type: ColumnType | "other"; readonly nullable: boolean }[] {
  const table = readTable(buffer);
  if (table === null) return [];
  return table.schema.fields.map((f) => ({ name: f.name, type: columnTypeOf(f.type), nullable: f.nullable }));
}

/** Number of rows in an Arrow IPC buffer (0 for a 0-byte buffer). */
export function rowCount(buffer: ArrayBuffer): number {
  return readTable(buffer)?.numRows ?? 0;
}

function toCell(v: unknown): CellValue {
  if (v === null || v === undefined) return null;
  if (typeof v === "bigint") return Number(v);
  if (typeof v === "number" || typeof v === "string" || typeof v === "boolean") return v;
  return null;
}

/** Decode a small dataset buffer into plain rows; nulls stay null. Refuses more than 1,000 rows. */
export function decodeRows(buffer: ArrayBuffer): PlainRow[] {
  const table = readTable(buffer);
  if (table === null) return [];
  if (table.numRows > MAX_OBJECT_ROWS) throw new RangeError(`arrow: ${table.numRows} rows exceed the ${MAX_OBJECT_ROWS}-row object decode limit`);
  const names = table.schema.fields.map((f) => f.name);
  const cols = names.map((n) => table.getChild(n));
  const out: PlainRow[] = [];
  for (let i = 0; i < table.numRows; i++) {
    const row: PlainRow = {};
    for (let c = 0; c < names.length; c++) {
      const name = names[c];
      if (name === undefined) continue;
      row[name] = toCell(cols[c]?.get(i));
    }
    out.push(row);
  }
  return out;
}

/** A Float64 column as a typed array with NaN at every null (chunk-aware, no per-row objects). */
export function float64Column(table: Table, name: string): Float64Array {
  const out = new Float64Array(table.numRows).fill(Number.NaN);
  const vec = table.getChild(name);
  if (vec === null) return out;
  let at = 0;
  for (const d of vec.data) {
    const values = d.values as Float64Array;
    const bitmap = d.nullCount > 0 ? d.nullBitmap : undefined;
    const off = d.offset;
    if (bitmap === undefined || bitmap.length === 0) {
      out.set(values.subarray(off, off + d.length), at);
    } else {
      for (let i = 0; i < d.length; i++) {
        const j = off + i;
        if (((bitmap[j >> 3] ?? 0) >> (j & 7)) & 1) out[at + i] = values[j] ?? Number.NaN;
      }
    }
    at += d.length;
  }
  return out;
}

/** An Int64 nanosecond column as epoch seconds (NaN at nulls), read through an Int32 view (no BigInt per row). */
function nsColumnAsSeconds(table: Table, name: string): Float64Array {
  const out = new Float64Array(table.numRows).fill(Number.NaN);
  const vec = table.getChild(name);
  if (vec === null) return out;
  let at = 0;
  for (const d of vec.data) {
    const values = d.values as BigInt64Array;
    const words = new Int32Array(values.buffer, values.byteOffset, values.length * 2);
    const bitmap = d.nullCount > 0 ? d.nullBitmap : undefined;
    const hasNulls = bitmap !== undefined && bitmap.length > 0;
    for (let i = 0; i < d.length; i++) {
      const j = d.offset + i;
      if (hasNulls && !(((bitmap[j >> 3] ?? 0) >> (j & 7)) & 1)) continue;
      const lo = words[2 * j] ?? 0;
      const hi = words[2 * j + 1] ?? 0;
      out[at + i] = (hi * 4294967296 + (lo >>> 0)) / 1e9;
    }
    at += d.length;
  }
  return out;
}

/** The canonical OHLCV Arrow schema. */
export const OHLCV_COLUMNS: readonly ColumnDef[] = [
  { name: "timestamp_ns", type: "i64", nullable: false },
  { name: "open", type: "f64", nullable: true },
  { name: "high", type: "f64", nullable: true },
  { name: "low", type: "f64", nullable: true },
  { name: "close", type: "f64", nullable: true },
  { name: "volume", type: "f64", nullable: true },
];

/** Encode bars (time in UTC epoch seconds; NaN = missing) as a canonical OHLCV buffer. */
export function encodeOhlcv(bars: Bars): ArrayBuffer {
  const n = bars.length;
  const ts = new BigInt64Array(n);
  for (let i = 0; i < n; i++) ts[i] = BigInt(Math.round(bars.time[i] ?? 0)) * 1_000_000_000n;
  const f = (name: string, values: Float64Array): ColumnInput => ({ name, nullable: true, col: { type: "f64", values } });
  return encodeColumns(
    [
      { name: "timestamp_ns", nullable: false, col: { type: "i64", values: ts } },
      f("open", bars.open),
      f("high", bars.high),
      f("low", bars.low),
      f("close", bars.close),
      f("volume", bars.volume),
    ],
    n,
  );
}

/** Decode a canonical OHLCV buffer into Bars (time = UTC epoch seconds; NaN at every null). */
export function decodeOhlcv(buffer: ArrayBuffer): Bars {
  const table = readTable(buffer);
  if (table === null) return allocBars(0);
  return {
    length: table.numRows,
    time: nsColumnAsSeconds(table, "timestamp_ns"),
    open: float64Column(table, "open"),
    high: float64Column(table, "high"),
    low: float64Column(table, "low"),
    close: float64Column(table, "close"),
    volume: float64Column(table, "volume"),
  };
}

/** One row of the canonical quote snapshot (topic `market:quote:<FIGI>`); NaN for missing. */
export interface QuoteRow {
  readonly figi: string;
  readonly tsNs: number;
  readonly bid: number;
  readonly ask: number;
  readonly last: number;
  readonly bidSize: number;
  readonly askSize: number;
  readonly volume: number;
}

export const QUOTE_COLUMNS: readonly ColumnDef[] = [
  { name: "figi", type: "utf8", nullable: false },
  { name: "timestamp_ns", type: "i64", nullable: false },
  { name: "bid", type: "f64", nullable: true },
  { name: "ask", type: "f64", nullable: true },
  { name: "last", type: "f64", nullable: true },
  { name: "bid_size", type: "f64", nullable: true },
  { name: "ask_size", type: "f64", nullable: true },
  { name: "volume", type: "f64", nullable: true },
];

/** Encode quote rows (NaN = missing) as a canonical quote-snapshot buffer. */
export function encodeQuotes(rows: readonly QuoteRow[]): ArrayBuffer {
  const f = (name: string, pick: (r: QuoteRow) => number): ColumnInput => ({
    name,
    nullable: true,
    col: { type: "f64", values: rows.map(pick) },
  });
  return encodeColumns(
    [
      { name: "figi", nullable: false, col: { type: "utf8", values: rows.map((r) => r.figi) } },
      { name: "timestamp_ns", nullable: false, col: { type: "i64", values: rows.map((r) => BigInt(Math.round(r.tsNs))) } },
      f("bid", (r) => r.bid),
      f("ask", (r) => r.ask),
      f("last", (r) => r.last),
      f("bid_size", (r) => r.bidSize),
      f("ask_size", (r) => r.askSize),
      f("volume", (r) => r.volume),
    ],
    rows.length,
  );
}

type ChildVector = ReturnType<ArrowTable["getChild"]>;

interface QuoteCols {
  readonly figi: ChildVector;
  readonly ts: ChildVector;
  readonly f: Readonly<Record<"bid" | "ask" | "last" | "bid_size" | "ask_size" | "volume", Float64Array>>;
}

function quoteRowAt(cols: QuoteCols, i: number): QuoteRow {
  const num = (k: keyof typeof cols.f): number => cols.f[k][i] ?? Number.NaN;
  const ts = cols.ts?.get(i) as bigint | null | undefined;
  const figi = cols.figi?.get(i) as string | null | undefined;
  // A polled last price has no top of book: the host sends price 0 with size 0 for that
  // side (SPEC-0006 A4.5), which reads as missing, never as a zero quote.
  const [bid, bidSize] = side(num("bid"), num("bid_size"));
  const [ask, askSize] = side(num("ask"), num("ask_size"));
  return {
    figi: figi ?? "",
    tsNs: ts === null || ts === undefined ? Number.NaN : Number(ts),
    bid,
    ask,
    last: num("last"),
    bidSize,
    askSize,
    volume: num("volume"),
  };
}

function side(price: number, size: number): readonly [number, number] {
  return price === 0 && size === 0 ? [Number.NaN, Number.NaN] : [price, size];
}

function quoteCols(table: Table): QuoteCols {
  return {
    figi: table.getChild("figi"),
    ts: table.getChild("timestamp_ns"),
    f: {
      bid: float64Column(table, "bid"),
      ask: float64Column(table, "ask"),
      last: float64Column(table, "last"),
      bid_size: float64Column(table, "bid_size"),
      ask_size: float64Column(table, "ask_size"),
      volume: float64Column(table, "volume"),
    },
  };
}

/** Decode a quote batch into rows (NaN for missing). Refuses more than 1,000 rows. */
export function decodeQuoteRows(buffer: ArrayBuffer): QuoteRow[] {
  const table = readTable(buffer);
  if (table === null) return [];
  if (table.numRows > MAX_OBJECT_ROWS) throw new RangeError(`arrow: ${table.numRows} rows exceed the ${MAX_OBJECT_ROWS}-row object decode limit`);
  const cols = quoteCols(table);
  const out: QuoteRow[] = [];
  for (let i = 0; i < table.numRows; i++) out.push(quoteRowAt(cols, i));
  return out;
}

/** The last row of a quote batch (any size), or null for an empty or 0-byte buffer. */
export function decodeLatestQuote(buffer: ArrayBuffer): QuoteRow | null {
  const table = readTable(buffer);
  if (table === null || table.numRows === 0) return null;
  return quoteRowAt(quoteCols(table), table.numRows - 1);
}
