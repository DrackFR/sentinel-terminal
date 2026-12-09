// Arrow OHLCV ingestion (SPEC-0008 §4.4 "Arrow ingestion", §4.4.1, §5).
// Canonical stream: timestamp_ns Int64 (UTC ns), open/high/low/close/volume Float64; any column
// may carry nulls. Values are read straight from the column buffers and the validity bitmaps:
// no JSON, no per-row objects. An Arrow null or a non-finite value becomes NaN, never 0.
import {
  DataType,
  Field,
  Float64,
  Int64,
  RecordBatch,
  Schema,
  Struct,
  Table,
  TimeUnit,
  makeData,
  tableFromIPC,
  tableToIPC,
  type Data,
} from "apache-arrow";
import { allocBars, type Bars } from "./core/types";

export { closeOnly } from "./core/series";

export const OHLCV_TIME_COLUMN = "timestamp_ns";
export const OHLCV_VALUE_COLUMNS = ["open", "high", "low", "close", "volume"] as const;
export type OhlcvValueColumn = (typeof OHLCV_VALUE_COLUMNS)[number];

const LITTLE_ENDIAN = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;
const TWO_POW_32 = 4_294_967_296;

function timeDivisor(type: DataType): number {
  if (DataType.isTimestamp(type)) {
    switch (type.unit) {
      case TimeUnit.SECOND:
        return 1;
      case TimeUnit.MILLISECOND:
        return 1e3;
      case TimeUnit.MICROSECOND:
        return 1e6;
      default:
        return 1e9;
    }
  }
  return 1e9; // `timestamp_ns` as a plain Int64 (canonical) or a float: nanoseconds.
}

/** Copies one Arrow chunk into `out[row .. row + d.length)`, applying `divisor`, NaN-ing nulls and non-finite values. */
function copyChunk(d: Data, out: Float64Array, row: number, divisor: number, column: string): void {
  const len = d.length;
  if (len === 0) return;
  const type = d.type;
  const vals = d.values as ArrayLike<number | bigint> & ArrayBufferView;
  if (DataType.isFloat(type) && type.precision !== 0) {
    out.set((vals as Float64Array | Float32Array).subarray(0, len), row);
  } else if ((DataType.isInt(type) || DataType.isTimestamp(type)) && (DataType.isTimestamp(type) || type.bitWidth === 64)) {
    const signed = DataType.isTimestamp(type) || (DataType.isInt(type) && type.isSigned);
    if (LITTLE_ENDIAN) {
      const w = new Int32Array(vals.buffer, vals.byteOffset, len * 2);
      for (let i = 0; i < len; i++) {
        const lo = (w[2 * i] as number) >>> 0;
        const hiRaw = w[2 * i + 1] as number;
        const hi = signed ? hiRaw : hiRaw >>> 0;
        out[row + i] = hi * TWO_POW_32 + lo;
      }
    } else {
      const big = vals as unknown as BigInt64Array;
      for (let i = 0; i < len; i++) out[row + i] = Number(big[i] as bigint);
    }
  } else if (DataType.isInt(type)) {
    out.set((vals as Int32Array).subarray(0, len), row);
  } else {
    throw new TypeError(`OHLCV Arrow column "${column}" has unsupported type ${String(type)}`);
  }

  const end = row + len;
  if (divisor !== 1) {
    for (let i = row; i < end; i++) out[i] = (out[i] as number) / divisor;
  }
  // Non-finite (NaN, +/-Infinity) -> NaN: x - x is 0 only for finite x.
  for (let i = row; i < end; i++) {
    const v = out[i] as number;
    if (v - v !== 0) out[i] = Number.NaN;
  }
  // Arrow nulls (validity bit 0) -> NaN; the value slot under a null is meaningless (often 0).
  const bitmap = d.nullBitmap as Uint8Array | undefined;
  if (d.nullCount > 0 && bitmap !== undefined && bitmap.length > 0) {
    const off = d.offset;
    for (let i = 0; i < len; i++) {
      const bit = off + i;
      const byte = bitmap[bit >> 3] as number;
      if (byte === 0xff) {
        // Skip to the end of this fully valid byte.
        i += 7 - (bit & 7);
        continue;
      }
      if ((byte & (1 << (bit & 7))) === 0) out[row + i] = Number.NaN;
    }
  }
}

function readColumn(table: Table, name: string, out: Float64Array, divisorOf: (t: DataType) => number): boolean {
  const vec = table.getChild(name);
  if (vec === null) return false;
  const divisor = divisorOf(vec.type as DataType);
  let row = 0;
  for (const d of vec.data as readonly Data[]) {
    copyChunk(d, out, row, divisor, name);
    row += d.length;
  }
  return true;
}

/**
 * Decodes a canonical OHLCV Arrow IPC stream into bar columns. `time` = timestamp_ns / 1e9
 * (UTC epoch s). Nulls and non-finite values become NaN. A missing value column stays all-NaN
 * (e.g. a close-only series); a missing `timestamp_ns` column throws `TypeError`. A zero-length
 * buffer, or a stream without record batches, decodes to 0 bars.
 */
export function decodeOhlcvArrow(buffer: ArrayBuffer | Uint8Array): Bars {
  if (buffer.byteLength === 0) return allocBars(0);
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  const table = tableFromIPC(bytes);
  const n = table.numRows;
  const bars = allocBars(n);
  if (n === 0) return bars;
  if (!readColumn(table, OHLCV_TIME_COLUMN, bars.time, timeDivisor)) {
    throw new TypeError(`OHLCV Arrow stream has no "${OHLCV_TIME_COLUMN}" column`);
  }
  const one = (): number => 1;
  readColumn(table, "open", bars.open, one);
  readColumn(table, "high", bars.high, one);
  readColumn(table, "low", bars.low, one);
  readColumn(table, "close", bars.close, one);
  readColumn(table, "volume", bars.volume, one);
  return bars;
}

/** Schema-metadata key/value the desktop backend sets on a stream served (in part) by a
 *  personal-use source (`sentinel_core::USE_CLASS_METADATA_KEY`, owner decision 2026-12-09). */
export const USE_CLASS_METADATA_KEY = "sentinel.use_class";
export const PERSONAL_USE_METADATA_VALUE = "personal_use";

/** Whether an OHLCV Arrow stream carries the personal-use label (D5). An empty or unreadable
 *  buffer is not labelled. */
export function isPersonalUseArrow(buffer: ArrayBuffer | Uint8Array): boolean {
  if (buffer.byteLength === 0) return false;
  try {
    const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
    return tableFromIPC(bytes).schema.metadata.get(USE_CLASS_METADATA_KEY) === PERSONAL_USE_METADATA_VALUE;
  } catch {
    return false;
  }
}

/** Validity bitmap (bit set = valid) for `col`; `null` when every value is valid. */
function validity(col: Float64Array, n: number): { bitmap: Uint8Array; nulls: number } | null {
  let nulls = 0;
  for (let i = 0; i < n; i++) if ((col[i] as number) !== (col[i] as number)) nulls++;
  if (nulls === 0) return null;
  const bitmap = new Uint8Array(((n + 63) & ~63) >> 3);
  for (let i = 0; i < n; i++) {
    if ((col[i] as number) === (col[i] as number)) bitmap[i >> 3] = (bitmap[i >> 3] as number) | (1 << (i & 7));
  }
  return { bitmap, nulls };
}

export interface EncodeOhlcvOptions {
  /** Value columns to write (default: all five). Omitting open/high/low builds a close-only stream. */
  readonly columns?: readonly OhlcvValueColumn[];
}

/**
 * Encodes bars as a canonical OHLCV Arrow IPC stream (fixtures and tests). NaN values are written
 * as real Arrow nulls (validity bit 0); `time` is written as Int64 nanoseconds.
 */
export function encodeOhlcvArrow(bars: Bars, opts: EncodeOhlcvOptions = {}): ArrayBuffer {
  const n = bars.length;
  const columns = opts.columns ?? OHLCV_VALUE_COLUMNS;

  const ns = new BigInt64Array(n);
  const tCol = bars.time.subarray(0, n);
  for (let i = 0; i < n; i++) {
    const t = tCol[i] as number;
    ns[i] = t === t ? BigInt(Math.round(t * 1e9)) : 0n;
  }
  const tValid = validity(tCol, n);
  const timeType = new Int64();
  const fields: Field[] = [new Field(OHLCV_TIME_COLUMN, timeType, tValid !== null)];
  const children: Data[] = [
    tValid === null
      ? makeData({ type: timeType, length: n, nullCount: 0, data: ns })
      : makeData({ type: timeType, length: n, nullCount: tValid.nulls, nullBitmap: tValid.bitmap, data: ns }),
  ];

  for (const name of OHLCV_VALUE_COLUMNS) {
    if (!columns.includes(name)) continue;
    const src = bars[name].subarray(0, n);
    const data = new Float64Array(n);
    for (let i = 0; i < n; i++) {
      const v = src[i] as number;
      // The value slot under a null is masked by the validity bitmap; it is zero-filled exactly as
      // the apache-arrow builders do, so a reader that ignored the bitmap would be caught by tests.
      data[i] = v === v ? v : 0;
    }
    const valid = validity(src, n);
    const type = new Float64();
    fields.push(new Field(name, type, true));
    children.push(
      valid === null
        ? makeData({ type, length: n, nullCount: 0, data })
        : makeData({ type, length: n, nullCount: valid.nulls, nullBitmap: valid.bitmap, data }),
    );
  }

  const schema = new Schema(fields);
  const struct = makeData({ type: new Struct(fields), length: n, nullCount: 0, children });
  const table = new Table([new RecordBatch(schema, struct)]);
  const bytes = tableToIPC(table, "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}
