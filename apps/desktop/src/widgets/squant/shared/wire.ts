// Wire constants and the output metadata contract (SPEC-0016 §4.5, A1.1 P-1). Every metadata value
// is untrusted UTF-8 text from a sandboxed process: a value over its byte limit, or one that fails to
// parse, is treated as absent, and nothing is ever rendered as HTML. `apps/contracts.ts` re-exports
// `META` and `JOB_TOPICS` (the frozen contract surface); they live here so that every folder of the
// pack can read them without importing a value from `apps/`.

/** Arrow schema metadata keys written on every app output. */
export const META = {
  demo: "squant.demo",
  asOf: "squant.as_of",
  maxKnownAt: "squant.max_known_at",
  queryHash: "squant.query_hash",
  /** JSON object merged into the renderer options (`RenderOptions` of the output's kind). */
  render: "squant.render",
  /** Name of the key column used for `select_param` (default: first column). */
  key: "squant.key",
  /**
   * JSON object, param name → string value: the values this run actually used, after defaults,
   * `select_param` and clamps. Shown in the control bar's selection chips (display only).
   */
  effective: "squant.effective_params",
  /** Plain-text descriptor shown dimmed after the output title (unit, basis, scope). */
  subtitle: "squant.subtitle",
} as const;

/** Event topics on `squant_events`. */
export const JOB_TOPICS = {
  started: "studio.job.started",
  progress: "studio.job.progress",
  log: "studio.job.log",
  finished: "studio.job.finished",
} as const;

/** Maximum UTF-8 byte length of each metadata value (§4.5 metadata table). */
export const META_MAX_BYTES: Readonly<Record<(typeof META)[keyof typeof META], number>> = {
  "squant.render": 16 * 1024,
  "squant.subtitle": 256,
  "squant.effective_params": 4 * 1024,
  "squant.key": 128,
  "squant.demo": 8,
  "squant.as_of": 64,
  "squant.query_hash": 64,
  "squant.max_known_at": 64,
};

const encoder = new TextEncoder();

/** UTF-8 byte length without allocating for short ASCII values. */
export function utf8Bytes(s: string): number {
  // Every UTF-16 unit encodes to at most 3 bytes; a short string cannot exceed a limit it is far below.
  if (s.length * 3 <= 64) {
    let ascii = true;
    for (let i = 0; i < s.length; i += 1) {
      if (s.charCodeAt(i) > 0x7f) {
        ascii = false;
        break;
      }
    }
    if (ascii) return s.length;
  }
  return encoder.encode(s).length;
}

/** The value of a declared metadata key, or undefined when absent or over its byte limit. */
export function metaValue(meta: ReadonlyMap<string, string>, key: (typeof META)[keyof typeof META]): string | undefined {
  const raw = meta.get(key);
  if (raw === undefined) return undefined;
  // Cheap pre-check: a string longer (in UTF-16 units) than the byte limit is over it.
  const limit = META_MAX_BYTES[key];
  if (raw.length > limit || utf8Bytes(raw) > limit) return undefined;
  return raw;
}

function parseObject(raw: string | undefined): Record<string, unknown> | undefined {
  if (raw === undefined) return undefined;
  try {
    const v: unknown = JSON.parse(raw);
    return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}

/** `squant.render` as a plain object ({} when absent, oversized, unparsable or not an object). */
export function renderMeta(meta: ReadonlyMap<string, string>): Record<string, unknown> {
  return parseObject(metaValue(meta, META.render)) ?? {};
}

/** `squant.effective_params` (undefined unless it is an object whose values are all strings). */
export function effectiveParamsMeta(meta: ReadonlyMap<string, string>): Readonly<Record<string, string>> | undefined {
  const o = parseObject(metaValue(meta, META.effective));
  if (o === undefined) return undefined;
  for (const v of Object.values(o)) if (typeof v !== "string") return undefined;
  return o as Record<string, string>;
}

/** `squant.subtitle` as plain text (undefined when absent or over 256 bytes). */
export function subtitleMeta(meta: ReadonlyMap<string, string>): string | undefined {
  return metaValue(meta, META.subtitle);
}

/** `squant.key` (undefined when absent or over 128 bytes). */
export function rowKeyMeta(meta: ReadonlyMap<string, string>): string | undefined {
  return metaValue(meta, META.key);
}
