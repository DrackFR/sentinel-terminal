// QM column sets and the column-settings rules (SPEC-0008 §4.5 "Columns", §4.5.1 "Columns"). Pure.

export interface QuoteColumn {
  /** Column key: the Perspective column / expression name and the key stored in `cols`. */
  readonly key: string;
  /** Header text exactly as §4.5 (the freshness dot column has an empty header). */
  readonly header: string;
  /** Accessible name / tooltip of the header. */
  readonly title: string;
}

/** Quote view, exact §4.5 order. */
export const QUOTE_COLUMNS: readonly QuoteColumn[] = [
  { key: "symbol", header: "Symbol", title: "Symbol" },
  { key: "class", header: "Class", title: "Class" },
  { key: "last", header: "Last", title: "Last" },
  { key: "net", header: "Net", title: "Net change" },
  { key: "pct", header: "%", title: "Change %" },
  { key: "bid", header: "Bid", title: "Bid" },
  { key: "ask", header: "Ask", title: "Ask" },
  { key: "volume", header: "Volume", title: "Volume" },
  { key: "time", header: "Time", title: "Time" },
  { key: "fresh", header: "", title: "Freshness" },
];

/** Hidden but present in the Quote view (§4.5). Never user-visible, never stored in `cols`. */
export const QUOTE_HIDDEN_KEYS: readonly string[] = ["figi", "updated_utc"];

/** Performance view, exact §4.5 order. */
export const PERFORMANCE_COLUMNS: readonly QuoteColumn[] = [
  { key: "symbol", header: "Symbol", title: "Symbol" },
  { key: "last", header: "Last", title: "Last" },
  { key: "pct", header: "%", title: "Change %" },
  { key: "pct_5d", header: "5D %", title: "Change over 5 sessions %" },
  { key: "pct_1m", header: "1M %", title: "Change over 1 month %" },
  { key: "pct_ytd", header: "YTD %", title: "Year-to-date change %" },
  { key: "range_52w", header: "52W range", title: "Position in the 52-week range" },
];

export const DEFAULT_QUOTE_KEYS: readonly string[] = QUOTE_COLUMNS.map((c) => c.key);
/** Keys that can never be hidden (§4.5.1). */
export const NEVER_HIDDEN_KEYS: readonly string[] = ["symbol", "last"];
export const MAX_VISIBLE_COLUMNS = 14;

/** Every key a stored `cols` may hold: the Quote keys then the Performance-only keys (14 in total). */
export const KNOWN_COLUMN_KEYS: ReadonlySet<string> = new Set([
  ...DEFAULT_QUOTE_KEYS,
  ...PERFORMANCE_COLUMNS.map((c) => c.key),
]);

const COLUMN_BY_KEY: ReadonlyMap<string, QuoteColumn> = new Map(
  [...QUOTE_COLUMNS, ...PERFORMANCE_COLUMNS].map((c) => [c.key, c] as const),
);

export function columnByKey(key: string): QuoteColumn | undefined {
  return COLUMN_BY_KEY.get(key);
}

export function isKnownColumnKey(key: unknown): key is string {
  return typeof key === "string" && KNOWN_COLUMN_KEYS.has(key);
}

/** Removes `key`, then inserts it at clamp(at, 0, length). A non-finite `at` appends. */
export function placeKey(keys: readonly string[], key: string, at: number): string[] {
  const out = keys.filter((k) => k !== key);
  const pos = Number.isFinite(at) ? Math.min(Math.max(Math.trunc(at), 0), out.length) : out.length;
  out.splice(pos, 0, key);
  return out;
}

/**
 * Import/load cleaning of a stored `cols`: non-arrays give null (default order); unknown and
 * duplicate keys are dropped; an array with no key left gives null.
 */
export function cleanColumnKeys(raw: unknown): string[] | null {
  if (!Array.isArray(raw)) return null;
  const out: string[] = [];
  for (const k of raw) {
    if (isKnownColumnKey(k) && !out.includes(k)) out.push(k);
  }
  return out.length > 0 ? out.slice(0, MAX_VISIBLE_COLUMNS) : null;
}

/**
 * Visible column keys for `cols` (null → the default §4.5 order): unknown and duplicate keys are
 * dropped, `symbol` (first) and `last` (right after `symbol`) are re-inserted when missing, and at
 * most 14 unique keys are kept.
 */
export function visibleColumns(cols: readonly string[] | null): string[] {
  if (cols === null) return [...DEFAULT_QUOTE_KEYS];
  let out = cleanColumnKeys(cols) ?? [];
  if (!out.includes("symbol")) out = ["symbol", ...out];
  if (!out.includes("last")) out.splice(out.indexOf("symbol") + 1, 0, "last");
  if (out.length > MAX_VISIBLE_COLUMNS) {
    const keep = out.filter((k) => NEVER_HIDDEN_KEYS.includes(k));
    const rest = out.filter((k) => !NEVER_HIDDEN_KEYS.includes(k)).slice(0, MAX_VISIBLE_COLUMNS - keep.length);
    const allowed = new Set([...keep, ...rest]);
    out = out.filter((k) => allowed.has(k));
  }
  return out;
}

/** Hides `key` (no-op for `symbol` and `last`). Returns the new `cols`. */
export function hideColumn(cols: readonly string[] | null, key: string): string[] {
  const visible = visibleColumns(cols);
  return NEVER_HIDDEN_KEYS.includes(key) ? visible : visible.filter((k) => k !== key);
}

/** Shows a known `key` at `at` (default: the end), within the 14-key cap. Returns the new `cols`. */
export function showColumn(cols: readonly string[] | null, key: string, at?: number): string[] {
  const visible = visibleColumns(cols);
  if (!isKnownColumnKey(key) || visible.includes(key) || visible.length >= MAX_VISIBLE_COLUMNS) return visible;
  return placeKey(visible, key, at ?? visible.length);
}
