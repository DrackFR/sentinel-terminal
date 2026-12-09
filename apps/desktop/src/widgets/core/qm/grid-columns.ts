// QM grid columns on Perspective (SPEC-0008 §4.5 "Columns", "Missing values"; §4.5.1 "Sort",
// "`Time` column"). Pure: no DOM, no Perspective import (Intl only). Every visible column is a
// Perspective expression whose name is its exact §4.5 header, so the Datagrid shows the headers
// and the values without any pack styling (SPEC-0020 A6.2: packs never style the grid). The
// expressions read only table columns (Perspective expressions cannot read other expressions)
// and yield null, never 0, when an input is missing: Perspective propagates null through
// arithmetic, and the reference columns are sanitised before they reach the table (a 0 base or
// an empty 52-week range becomes null, see `sanitizeReference`).
import { PERFORMANCE_COLUMNS, QUOTE_COLUMNS, visibleColumns, type QuoteColumn } from "./lists/columns";
import { LIST_INDEX_COLUMN, missingFlagColumn, perspectiveSort, type SortState } from "./lists/sort";
import { micTimeZone } from "./lists/time";

export type QmViewMode = "quote" | "performance";

/** How the view config treats a column (number format, sign colour, bar). */
export type CellKind = "symbol" | "class" | "price" | "change" | "pct" | "volume" | "time" | "fresh" | "range";

export interface GridColumn {
  /** Key of the §4.5.1 column model (`qm/lists/columns.ts`). */
  readonly key: string;
  /** Perspective column (expression) name = the header shown by the Datagrid. */
  readonly name: string;
  /** Perspective 5 expression over table columns. */
  readonly expr: string;
  /** Table columns the value needs; any of them null → the value is missing. */
  readonly deps: readonly string[];
  readonly kind: CellKind;
  /** Column the §4.5.1 sort orders by when it is not the shown expression itself. */
  readonly sortBy?: string;
}

/** Table column holding the row's unique display label (the grid shows it as `Symbol`). */
export const SYMBOL_COLUMN = "symbol";
/** Name of the hidden expression that carries the quote time as a datetime (§4.5 "Hidden but present"). */
export const UPDATED_UTC_COLUMN = "updated_utc";
/** Perspective column name of the freshness column: a blank header, as §4.5 has for the dot. */
export const FRESH_COLUMN_NAME = " ";
/** Table column holding the row's D5 freshness code (A, L, S, STALE, *), written by the pack. */
export const FRESH_TABLE_COLUMN = "fresh";
/** Table columns of the exchange clock (§4.5.1 `Time`): the zone offset and today's local day number. */
export const TZ_OFFSET_COLUMN = "tz_offset_ms";
export const LOCAL_DAY_COLUMN = "local_day";

/** Quote columns of the Arrow stream (`data/arrow.ts` QUOTE_COLUMNS) plus the reference and list columns. */
export const TABLE_REFERENCE_COLUMNS = ["prev_close", "ytd_base", "hi_52w", "lo_52w", "close_5d", "close_1m"] as const;
export type ReferenceColumn = (typeof TABLE_REFERENCE_COLUMNS)[number];
/** Pack-written columns: utf8 (`symbol`, `class`, `fresh`) and f64 (the rest). */
export const TABLE_LIST_COLUMNS = [SYMBOL_COLUMN, "class", LIST_INDEX_COLUMN, FRESH_TABLE_COLUMN, TZ_OFFSET_COLUMN, LOCAL_DAY_COLUMN] as const;
export const TABLE_TEXT_COLUMNS: ReadonlySet<string> = new Set([SYMBOL_COLUMN, "class", FRESH_TABLE_COLUMN]);

const q = (c: string): string => `"${c}"`;
const pctOf = (base: string): string => `(${q("last")} - ${q(base)}) / abs(${q(base)}) * 100`;
const UPDATED_EXPR = `datetime(floor(${q("timestamp_ns")} / 1000000))`;
const RANGE_EXPR = `var r := (${q("last")} - ${q("lo_52w")}) / (${q("hi_52w")} - ${q("lo_52w")}); r < 0 ? 0 : (r > 1 ? 1 : r)`;
const pad2 = (v: string, n: string): string => `var ${v} := if (${n} < 10) { concat('0', string(${n})) } else { string(${n}) };`;

/**
 * §4.5.1 `Time`: exchange-local `HH:MM:SS` when the quote's exchange-local day is today's
 * (`local_day`), else `MM/DD`; null (the Datagrid's missing label) when the time is missing. The
 * local time is the quote's UTC time plus the row's `tz_offset_ms`; the civil date of a day number
 * is the proleptic Gregorian conversion (days since 1970-01-01).
 */
export const TIME_EXPR = [
  `var t := floor(${q("timestamp_ns")} / 1000000) + ${q(TZ_OFFSET_COLUMN)};`,
  "var d := floor(t / 86400000);",
  "var s := floor((t - d * 86400000) / 1000);",
  "var hh := integer(floor(s / 3600));",
  "var mi := integer(floor((s % 3600) / 60));",
  "var se := integer(s % 60);",
  "var z := d + 719468;",
  "var era := floor(z / 146097);",
  "var doe := z - era * 146097;",
  "var yoe := floor((doe - floor(doe / 1460) + floor(doe / 36524) - floor(doe / 146096)) / 365);",
  "var doy := doe - (365 * yoe + floor(yoe / 4) - floor(yoe / 100));",
  "var mp := floor((5 * doy + 2) / 153);",
  "var dd := integer(doy - floor((153 * mp + 2) / 5) + 1);",
  "var mo := integer(if (mp < 10) { mp + 3 } else { mp - 9 });",
  pad2("p_hh", "hh"),
  pad2("p_mi", "mi"),
  pad2("p_se", "se"),
  pad2("p_mo", "mo"),
  pad2("p_dd", "dd"),
  `if (d == ${q(LOCAL_DAY_COLUMN)}) { concat(p_hh, ':', p_mi, ':', p_se) } else { concat(p_mo, '/', p_dd) }`,
].join("\n");

const DEFS: readonly GridColumn[] = [
  { key: "symbol", name: "Symbol", expr: q(SYMBOL_COLUMN), deps: [SYMBOL_COLUMN], kind: "symbol" },
  { key: "class", name: "Class", expr: q("class"), deps: ["class"], kind: "class" },
  { key: "last", name: "Last", expr: q("last"), deps: ["last"], kind: "price" },
  { key: "net", name: "Net", expr: `${q("last")} - ${q("prev_close")}`, deps: ["last", "prev_close"], kind: "change" },
  { key: "pct", name: "%", expr: pctOf("prev_close"), deps: ["last", "prev_close"], kind: "pct" },
  { key: "bid", name: "Bid", expr: q("bid"), deps: ["bid"], kind: "price" },
  { key: "ask", name: "Ask", expr: q("ask"), deps: ["ask"], kind: "price" },
  { key: "volume", name: "Volume", expr: q("volume"), deps: ["volume"], kind: "volume" },
  { key: "time", name: "Time", expr: TIME_EXPR, deps: ["timestamp_ns"], kind: "time", sortBy: UPDATED_UTC_COLUMN },
  { key: "fresh", name: FRESH_COLUMN_NAME, expr: q(FRESH_TABLE_COLUMN), deps: [FRESH_TABLE_COLUMN], kind: "fresh" },
  { key: "pct_5d", name: "5D %", expr: pctOf("close_5d"), deps: ["last", "close_5d"], kind: "pct" },
  { key: "pct_1m", name: "1M %", expr: pctOf("close_1m"), deps: ["last", "close_1m"], kind: "pct" },
  { key: "pct_ytd", name: "YTD %", expr: pctOf("ytd_base"), deps: ["last", "ytd_base"], kind: "pct" },
  { key: "range_52w", name: "52W range", expr: RANGE_EXPR, deps: ["last", "hi_52w", "lo_52w"], kind: "range" },
];

const BY_KEY: ReadonlyMap<string, GridColumn> = new Map(DEFS.map((d) => [d.key, d] as const));
const BY_NAME: ReadonlyMap<string, GridColumn> = new Map(DEFS.map((d) => [d.name, d] as const));

export const GRID_COLUMNS: readonly GridColumn[] = DEFS;

export function gridColumnByKey(key: string): GridColumn | undefined {
  return BY_KEY.get(key);
}

export function gridColumnByName(name: string): GridColumn | undefined {
  return BY_NAME.get(name);
}

/** Keys shown in `mode`: the stored Quote column set (null → §4.5 default) or the fixed Performance set. */
export function viewKeys(mode: QmViewMode, cols: readonly string[] | null): string[] {
  return mode === "performance" ? PERFORMANCE_COLUMNS.map((c) => c.key) : visibleColumns(cols);
}

/** The §4.5 headers of a column set (the freshness dot has an empty header). */
export function viewHeaders(keys: readonly string[]): string[] {
  const all: readonly QuoteColumn[] = [...QUOTE_COLUMNS, ...PERFORMANCE_COLUMNS];
  return keys.map((k) => all.find((c) => c.key === k)?.header ?? k);
}

/** Missing-flag expression over the column's table inputs (1 = a needed input is null). */
export function missingFlagFor(col: GridColumn): string {
  if (col.deps.length === 0) return "0";
  const cond = col.deps.map((d) => `is_null(${q(d)})`).join(" or ");
  return `if (${cond}) { 1 } else { 0 }`;
}

export type FilterTerm = [string, string, string];

export interface QmViewConfig {
  readonly table: string;
  readonly plugin: "Datagrid";
  readonly settings: false;
  readonly columns: string[];
  readonly expressions: Record<string, string>;
  readonly sort: [string, "asc" | "desc"][];
  readonly filter: FilterTerm[];
  readonly columns_config: Record<string, Record<string, unknown>>;
  readonly plugin_config: Record<string, unknown>;
}

export interface ViewConfigInput {
  readonly table: string;
  readonly mode: QmViewMode;
  readonly cols: readonly string[] | null;
  readonly sort: SortState;
  readonly filter: string;
  /** Width of the grid host in CSS px; when > 0 the columns share it (`columnWidths`). */
  readonly width?: number;
}

/** Fixed width of the blank-headed freshness column (one short code). */
export const FRESH_COLUMN_WIDTH_PX = 28;
/** Kept free for the Datagrid's vertical scrollbar, so the columns never force a horizontal one. */
export const SCROLLBAR_ALLOWANCE_PX = 16;
/** No column is sized below this; a narrower panel scrolls horizontally instead. */
export const MIN_COLUMN_WIDTH_PX = 44;

const WIDTH_WEIGHT: Readonly<Record<CellKind, number>> = {
  symbol: 1.4,
  class: 0.7,
  price: 1,
  change: 1,
  pct: 0.9,
  volume: 1,
  time: 1,
  fresh: 0,
  range: 1.4,
};

/**
 * Column widths that fill `width` px (owner capture note: the grid used only its content width). The
 * Datagrid has no fit-to-width option in 5.12.0, so each column gets the Datagrid's own per-column
 * `column_size_override` (px): the freshness column a fixed width, the others a weighted share of
 * the rest, floored, never below MIN_COLUMN_WIDTH_PX. Empty for a width <= 0 (not laid out yet).
 */
export function columnWidths(cols: readonly GridColumn[], width: number): Record<string, number> {
  const out: Record<string, number> = {};
  if (!Number.isFinite(width) || width <= 0 || cols.length === 0) return out;
  let free = Math.floor(width) - SCROLLBAR_ALLOWANCE_PX;
  let weight = 0;
  for (const c of cols) {
    if (c.kind === "fresh") free -= FRESH_COLUMN_WIDTH_PX;
    else weight += WIDTH_WEIGHT[c.kind];
  }
  for (const c of cols) {
    out[c.name] = c.kind === "fresh" ? FRESH_COLUMN_WIDTH_PX : Math.max(MIN_COLUMN_WIDTH_PX, Math.floor((free * WIDTH_WEIGHT[c.kind]) / weight));
  }
  return out;
}

const PRICE_FORMAT = { minimumFractionDigits: 2, maximumFractionDigits: 2 };
const SIGNED_FORMAT = { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: "exceptZero" };

function columnConfig(col: GridColumn): Record<string, unknown> | undefined {
  switch (col.kind) {
    case "price":
      return { fg_mode: "disabled", number_format: PRICE_FORMAT };
    case "volume":
      return { fg_mode: "disabled", number_format: { notation: "compact", minimumFractionDigits: 0, maximumFractionDigits: 1 } };
    case "change":
    case "pct":
      // Sign colours come from the theme's pos/neg cell variables (mapped to --up / --down).
      return { fg_mode: "color", number_format: SIGNED_FORMAT };
    case "range":
      return { fg_mode: "bar", fg_gradient: 1 };
    default:
      return undefined;
  }
}

/** The column a header click on Perspective column `name` sorts, or undefined (the freshness column is not sortable). */
export function sortableColumnByName(name: string): GridColumn | undefined {
  const col = BY_NAME.get(name);
  return col === undefined || col.kind === "fresh" ? undefined : col;
}

/** Sort header name for a §4.5.1 sort state, or the hidden list order. */
export function sortConfig(state: SortState): { expressions: Record<string, string>; sort: [string, "asc" | "desc"][] } {
  const col = state === null ? undefined : gridColumnByKey(state.key);
  if (state === null || col === undefined) {
    const base = perspectiveSort(null);
    return { expressions: { ...base.expressions }, sort: base.sort.map((s) => [s[0], s[1]]) };
  }
  // perspectiveSort keys the flag and the sort by the column key; the grid's column is the
  // header-named expression (or its `sortBy` column), and its flag must read table columns, so both
  // are mapped here.
  const base = perspectiveSort(state);
  const flag = missingFlagColumn(col.key);
  const by = col.sortBy ?? col.name;
  const sort = base.sort.map(([c, d]): [string, "asc" | "desc"] => [c === state.key ? by : c, d]);
  return { expressions: { [flag]: missingFlagFor(col) }, sort };
}

/** The `restore()` config of the QM viewer (§4.5): exact column set, sort, filter, expressions and, once the
 *  host is laid out, the column widths that fill it (`columnWidths`). */
export function buildViewConfig(input: ViewConfigInput): QmViewConfig {
  const keys = viewKeys(input.mode, input.cols);
  const cols = keys.map((k) => gridColumnByKey(k)).filter((c): c is GridColumn => c !== undefined);
  const expressions: Record<string, string> = {};
  for (const d of DEFS) expressions[d.name] = d.expr;
  expressions[UPDATED_UTC_COLUMN] = UPDATED_EXPR;
  const s = sortConfig(input.sort);
  Object.assign(expressions, s.expressions);
  const columns_config: Record<string, Record<string, unknown>> = {};
  const widths = columnWidths(cols, input.width ?? 0);
  for (const c of cols) {
    const cc = columnConfig(c);
    const w = widths[c.name];
    if (w !== undefined) columns_config[c.name] = { ...cc, column_size_override: w };
    else if (cc !== undefined) columns_config[c.name] = cc;
  }
  const text = input.filter.trim().toUpperCase();
  return {
    table: input.table,
    plugin: "Datagrid",
    settings: false,
    columns: cols.map((c) => c.name),
    expressions,
    sort: s.sort,
    filter: text === "" ? [] : [["Symbol", "contains", text]],
    columns_config,
    plugin_config: { edit_mode: "READ_ONLY" },
  };
}

export interface ReferenceInput {
  readonly prevClose: number | null;
  readonly ytdBase: number | null;
  readonly hi52w: number | null;
  readonly lo52w: number | null;
  readonly close5d: number | null;
  readonly close1m: number | null;
}

const base = (v: number | null): number | null => (v === null || !Number.isFinite(v) || v === 0 ? null : v);

/** Reference values as written to the table: a 0 or non-finite base and an empty 52W range become null. */
export function sanitizeReference(r: ReferenceInput): Record<ReferenceColumn, number | null> {
  const hi = r.hi52w !== null && Number.isFinite(r.hi52w) ? r.hi52w : null;
  const lo = r.lo52w !== null && Number.isFinite(r.lo52w) ? r.lo52w : null;
  const rangeOk = hi !== null && lo !== null && hi > lo;
  return {
    prev_close: base(r.prevClose),
    ytd_base: base(r.ytdBase),
    hi_52w: rangeOk ? hi : null,
    lo_52w: rangeOk ? lo : null,
    close_5d: base(r.close5d),
    close_1m: base(r.close1m),
  };
}

/**
 * Unique display labels of the list rows, in order: the item's symbol, and for a symbol already
 * used by an earlier row, `symbol (n)` with the smallest free n >= 2. The grid shows the label as
 * `Symbol` and maps a clicked label back to its FIGI, so the FIGI never has to be displayed.
 */
export function displayLabels(items: readonly { readonly symbol: string }[]): string[] {
  const used = new Set<string>();
  return items.map((it) => {
    let label = it.symbol;
    for (let n = 2; used.has(label); n++) label = `${it.symbol} (${n})`;
    used.add(label);
    return label;
  });
}

const DAY_MS = 86_400_000;
const offsetFormatters = new Map<string, Intl.DateTimeFormat>();

/** UTC offset of `tz` at `ms`, in ms (wall time minus UTC). */
export function zoneOffsetMs(tz: string, ms: number): number {
  let f = offsetFormatters.get(tz);
  if (f === undefined) {
    f = new Intl.DateTimeFormat("en-US", {
      timeZone: tz,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    });
    offsetFormatters.set(tz, f);
  }
  const part: Record<string, number> = {};
  for (const p of f.formatToParts(ms)) if (p.type !== "literal") part[p.type] = Number(p.value);
  const wall = Date.UTC(part["year"] ?? 1970, (part["month"] ?? 1) - 1, part["day"] ?? 1, (part["hour"] ?? 0) % 24, part["minute"] ?? 0, part["second"] ?? 0);
  return wall - Math.floor(ms / 1000) * 1000;
}

/**
 * The exchange clock a row's `Time` expression reads (§4.5.1): the zone offset of the MIC's time
 * zone (UTC for crypto, FX and unknown MICs) at `nowMs`, and the exchange-local day number of
 * `nowMs` (days since 1970-01-01). `nowMs` is the demo instant in demo mode.
 */
export function exchangeClock(mic: string | null, nowMs: number): { readonly offsetMs: number; readonly day: number } {
  const tz = micTimeZone(mic) ?? "UTC";
  const offsetMs = zoneOffsetMs(tz, nowMs);
  return { offsetMs, day: Math.floor((nowMs + offsetMs) / DAY_MS) };
}
