// Arrow IPC builder for demo outputs (SPEC-0016 §4.15): every payload is a real Arrow IPC stream
// built with `apache-arrow`, tagged `squant.demo = "true"` plus the provenance metadata the host
// reads (`squant.as_of`, `squant.query_hash`, `squant.render`, `squant.key`).
import { DateMillisecond, Float64, Utf8, Bool, makeVector, tableToIPC, Table, vectorFromArray, type Vector } from "apache-arrow";
import { META } from "../apps/contracts";

export type DemoColumn =
  | { readonly kind: "f64"; readonly values: readonly (number | null)[] }
  | { readonly kind: "utf8"; readonly values: readonly (string | null)[] }
  | { readonly kind: "bool"; readonly values: readonly (boolean | null)[] }
  /** Epoch milliseconds (UTC midnight for dates). */
  | { readonly kind: "date"; readonly values: readonly number[] };

export const f64 = (values: readonly (number | null)[]): DemoColumn => ({ kind: "f64", values });
export const utf8 = (values: readonly (string | null)[]): DemoColumn => ({ kind: "utf8", values });
export const bool = (values: readonly (boolean | null)[]): DemoColumn => ({ kind: "bool", values });
export const date = (values: readonly number[]): DemoColumn => ({ kind: "date", values });

export interface DemoOutputMeta {
  readonly asOf: string;
  readonly queryHash: string;
  readonly render?: Readonly<Record<string, unknown>>;
  readonly key?: string;
  /** Extra metadata (e.g. `squant.max_known_at` in tests). */
  readonly extra?: Readonly<Record<string, string>>;
  /** Defaults to true; tests may build non-demo outputs. */
  readonly demo?: boolean;
}

function vector(c: DemoColumn): Vector {
  switch (c.kind) {
    case "f64":
      return vectorFromArray(c.values as (number | null)[], new Float64());
    case "utf8":
      return vectorFromArray(c.values as (string | null)[], new Utf8());
    case "bool":
      return vectorFromArray(c.values as (boolean | null)[], new Bool());
    case "date":
      return makeVector({ type: new DateMillisecond(), data: BigInt64Array.from(c.values.map((v) => BigInt(v))) });
  }
}

/** Builds an Arrow IPC stream (ArrayBuffer) from named columns in the given order. */
export function buildArrow(columns: Readonly<Record<string, DemoColumn>>, meta: DemoOutputMeta): ArrayBuffer {
  const vecs: Record<string, Vector> = {};
  for (const [name, c] of Object.entries(columns)) vecs[name] = vector(c);
  const t = new Table(vecs);
  const md = t.schema.metadata;
  if (meta.demo !== false) md.set(META.demo, "true");
  md.set(META.asOf, meta.asOf);
  md.set(META.queryHash, meta.queryHash);
  if (meta.render !== undefined) md.set(META.render, JSON.stringify(meta.render));
  if (meta.key !== undefined) md.set(META.key, meta.key);
  for (const [k, v] of Object.entries(meta.extra ?? {})) md.set(k, v);
  const bytes = tableToIPC(t, "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

/** UTC midnight epoch-ms for an ISO date. */
export function dayMs(iso: string): number {
  return Date.parse(`${iso}T00:00:00Z`);
}

/** Weekdays (Mon–Fri) between two ISO dates inclusive, as epoch-ms. */
export function weekdays(startIso: string, endIso: string): number[] {
  const out: number[] = [];
  for (let t = dayMs(startIso); t <= dayMs(endIso); t += 86_400_000) {
    const wd = new Date(t).getUTCDay();
    if (wd !== 0 && wd !== 6) out.push(t);
  }
  return out;
}

/** Month-end epoch-ms for `n` months ending at the month of `endIso`. */
export function monthEnds(endIso: string, n: number): number[] {
  const end = new Date(dayMs(endIso));
  const out: number[] = [];
  for (let i = n - 1; i >= 0; i -= 1) {
    out.push(Date.UTC(end.getUTCFullYear(), end.getUTCMonth() - i + 1, 0));
  }
  return out;
}
