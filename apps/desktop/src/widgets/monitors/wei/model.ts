// WEI view model (SPEC-0021 §4.3): views and column sets, the region-grouped display rows and the honest
// per-row values. Pure: no DOM, no clock (the caller passes `nowMs`).
import { DASH } from "../../../ui/format";
import type { IndexSnapshotRow } from "../data/datasets";
import { WEI_CASH_INDICES, WEI_REGIONS, weiIndexById, type WeiIndex, type WeiRegion } from "../data/universes/wei";
import { exchangeTime, fmtFractionPct, fmtLevel, ratioChange } from "../shared/format";

export type WeiView = "standard" | "session" | "performance";
export const WEI_VIEWS: readonly WeiView[] = ["standard", "session", "performance"];
export const WEI_VIEW_LABEL: Readonly<Record<WeiView, string>> = { standard: "Standard", session: "Session", performance: "Performance" };

export type AvatWindow = "5D" | "10D" | "20D" | "30D";
export const AVAT_WINDOWS: readonly AvatWindow[] = ["5D", "10D", "20D", "30D"];

export interface WeiToggles {
  readonly trading: boolean;
  readonly volatility: boolean;
  readonly index: boolean;
  readonly futures: boolean;
  readonly avat: boolean;
}

export const DEFAULT_TOGGLES: WeiToggles = { trading: true, volatility: false, index: false, futures: false, avat: true };

// Perspective column names (the headers the grid shows).
export const COL = {
  index: "Index",
  tkr: "Tkr",
  spark: "2D",
  value: "Value",
  net: "Net chg",
  pct: "%Chg",
  avat: "Δ AVAT",
  advDec: "Adv/Dec",
  vol: "Vol 30D",
  ytd: "%YTD",
  time: "Time",
  high: "High",
  low: "Low",
  p5d: "5D %",
  p1m: "1M %",
  p3m: "3M %",
  p1y: "1Y %",
} as const;

/** Hidden columns: the row key, the display order and the row kind. */
export const KEY_COLUMN = "key";
export const ORDER_COLUMN = "ord";
export const KIND_COLUMN = "kind";

/** Numeric columns (colored by sign); every other display column is text. */
export const SIGNED_COLUMNS: ReadonlySet<string> = new Set([COL.net, COL.pct, COL.ytd, COL.p5d, COL.p1m, COL.p3m, COL.p1y]);
export const PERCENT_COLUMNS: ReadonlySet<string> = new Set([COL.pct, COL.ytd, COL.p5d, COL.p1m, COL.p3m, COL.p1y]);

/** Perspective table schema (every column the views can show). */
export const TABLE_SCHEMA: Readonly<Record<string, "string" | "float">> = {
  [KEY_COLUMN]: "string",
  [ORDER_COLUMN]: "float",
  [KIND_COLUMN]: "string",
  [COL.index]: "string",
  [COL.tkr]: "string",
  [COL.spark]: "string",
  [COL.value]: "string",
  [COL.net]: "float",
  [COL.pct]: "float",
  [COL.avat]: "string",
  [COL.advDec]: "string",
  [COL.vol]: "string",
  [COL.ytd]: "float",
  [COL.time]: "string",
  [COL.high]: "string",
  [COL.low]: "string",
  [COL.p5d]: "float",
  [COL.p1m]: "float",
  [COL.p3m]: "float",
  [COL.p1y]: "float",
};

/** The visible columns of a view, in the exact §4.3 order. */
export function columnsFor(view: WeiView, t: WeiToggles): string[] {
  switch (view) {
    case "session":
      return [COL.index, COL.spark, COL.value, COL.net, COL.pct, COL.time, COL.high, COL.low, COL.ytd];
    case "performance":
      return [COL.index, COL.value, COL.pct, COL.p5d, COL.p1m, COL.p3m, COL.ytd, COL.p1y];
    case "standard": {
      const out: string[] = [COL.index];
      if (t.index) out.push(COL.tkr);
      out.push(COL.spark, COL.value, COL.net, COL.pct);
      if (t.avat) out.push(COL.avat);
      if (t.trading && !t.futures) out.push(COL.advDec);
      if (t.volatility) out.push(COL.vol);
      out.push(COL.ytd);
      return out;
    }
  }
}

export function nextView(view: WeiView): WeiView {
  const i = WEI_VIEWS.indexOf(view);
  return WEI_VIEWS[(i + 1) % WEI_VIEWS.length] ?? "standard";
}

/** One display row: a region header or an index. */
export interface DisplayRow {
  readonly key: string;
  readonly kind: "group" | "index";
  readonly region: WeiRegion;
  /** The index (absent on a group row). */
  readonly index?: WeiIndex;
  readonly label: string;
}

/** Row key of a region header. */
export const groupKey = (region: WeiRegion): string => `grp:${region}`;

export function matchesFilter(ix: WeiIndex, filter: string): boolean {
  const f = filter.trim().toLowerCase();
  return f === "" || ix.name.toLowerCase().includes(f) || ix.tkr.toLowerCase().includes(f);
}

/** `*` when the row's level is delayed or end-of-day (personal-use sources are always treated as delayed). */
export function isDelayed(row: IndexSnapshotRow | undefined): boolean {
  if (row === undefined) return false;
  return row.personalUse || row.state === "eod" || (row.delayMin !== null && row.delayMin > 0);
}

/** Index label: name, then a trailing `*` when delayed. */
export function indexLabel(ix: WeiIndex, row: IndexSnapshotRow | undefined): string {
  return isDelayed(row) && row?.last !== null ? `${ix.name} *` : ix.name;
}

/**
 * The rows the grid shows: per region (fixed order) a header `▾ AMERICAS 6` (`▸` when collapsed) with the
 * count of matching indices, then the matching indices unless collapsed. A region without a match is
 * omitted entirely.
 */
export function displayRows(
  filter: string,
  collapsed: ReadonlySet<WeiRegion>,
  rowsById: ReadonlyMap<string, IndexSnapshotRow>,
): DisplayRow[] {
  const out: DisplayRow[] = [];
  for (const region of WEI_REGIONS) {
    const members = WEI_CASH_INDICES.filter((ix) => ix.region === region && matchesFilter(ix, filter));
    if (members.length === 0) continue;
    const closed = collapsed.has(region);
    out.push({ key: groupKey(region), kind: "group", region, label: `${closed ? "▸" : "▾"} ${region.toUpperCase()} ${members.length}` });
    if (closed) continue;
    for (const ix of members) out.push({ key: ix.id, kind: "index", region, index: ix, label: indexLabel(ix, rowsById.get(ix.id)) });
  }
  return out;
}

/** A row with a level to show (live or end-of-day). */
const hasLevel = (row: IndexSnapshotRow): boolean => (row.state === "live" || row.state === "eod") && row.last !== null;
const hasValue = (row: IndexSnapshotRow | undefined): row is IndexSnapshotRow => row !== undefined && hasLevel(row);

/** `MM/DD` of a `YYYY-MM-DD` session date. */
function sessionMmDd(date: string | null): string {
  return date !== null && /^\d{4}-\d{2}-\d{2}$/.test(date) ? `${date.slice(5, 7)}/${date.slice(8, 10)}` : DASH;
}

/** Columnar table data of `rows` (every schema column, nulls where a value is missing). */
export function tableColumns(rows: readonly DisplayRow[], rowsById: ReadonlyMap<string, IndexSnapshotRow>, nowMs: number): Record<string, (string | number | null)[]> {
  const cols: Record<string, (string | number | null)[]> = {};
  for (const name of Object.keys(TABLE_SCHEMA)) cols[name] = [];
  const push = (name: string, v: string | number | null): void => {
    cols[name]?.push(v);
  };
  rows.forEach((r, i) => {
    push(KEY_COLUMN, r.key);
    push(ORDER_COLUMN, i);
    push(KIND_COLUMN, r.kind);
    push(COL.index, r.label);
    if (r.kind === "group" || r.index === undefined) {
      for (const name of Object.keys(TABLE_SCHEMA)) {
        if (name !== KEY_COLUMN && name !== ORDER_COLUMN && name !== KIND_COLUMN && name !== COL.index) push(name, null);
      }
      return;
    }
    const ix = r.index;
    const snap = rowsById.get(ix.id);
    const v = hasValue(snap) ? snap : undefined;
    const last = v?.last ?? null;
    push(COL.tkr, ix.tkr);
    push(COL.spark, "");
    push(COL.value, fmtLevel(last));
    push(COL.net, last !== null && v?.prevClose !== null && v?.prevClose !== undefined ? last - v.prevClose : null);
    push(COL.pct, ratioChange(last, v?.prevClose ?? null));
    // Index volume and breadth need constituent data (BYOK/licensed, not in v1): never a number.
    push(COL.avat, DASH);
    push(COL.advDec, DASH);
    push(COL.vol, fmtFractionPct(v?.vol30d ?? null, 1));
    push(COL.ytd, ratioChange(last, v?.ytdBase ?? null));
    push(COL.time, v === undefined ? DASH : v.lastMs !== null ? exchangeTime(v.lastMs, ix.tz, nowMs) : sessionMmDd(v.sessionDate));
    push(COL.high, fmtLevel(v?.dayHigh ?? null));
    push(COL.low, fmtLevel(v?.dayLow ?? null));
    push(COL.p5d, ratioChange(last, v?.close5d ?? null));
    push(COL.p1m, ratioChange(last, v?.close1m ?? null));
    push(COL.p3m, ratioChange(last, v?.close3m ?? null));
    push(COL.p1y, ratioChange(last, v?.close1y ?? null));
  });
  return cols;
}

/** Fixed column widths (px); `Index` takes the rest of the host width, up to `MAX_INDEX_PX`. */
const FIXED_WIDTH: Readonly<Record<string, number>> = {
  [COL.tkr]: 64,
  [COL.spark]: 72,
  [COL.value]: 88,
  [COL.net]: 76,
  [COL.pct]: 66,
  [COL.avat]: 64,
  [COL.advDec]: 68,
  [COL.vol]: 64,
  [COL.ytd]: 70,
  [COL.time]: 54,
  [COL.high]: 84,
  [COL.low]: 84,
  [COL.p5d]: 64,
  [COL.p1m]: 64,
  [COL.p3m]: 64,
  [COL.p1y]: 64,
};
/** The Datagrid's own padding and vertical scrollbar (measured: the table is 29 px narrower than its host). */
const SCROLLBAR_ALLOWANCE_PX = 32;
const MIN_INDEX_PX = 120;
/** A wide panel keeps the figures next to the names instead of stretching the name column. */
const MAX_INDEX_PX = 260;

export function columnWidths(columns: readonly string[], hostWidth: number): Record<string, number> {
  const out: Record<string, number> = {};
  let used = 0;
  for (const c of columns) {
    const w = FIXED_WIDTH[c];
    if (w !== undefined) {
      out[c] = w;
      used += w;
    }
  }
  if (hostWidth > 0) out[COL.index] = Math.min(MAX_INDEX_PX, Math.max(MIN_INDEX_PX, Math.floor(hostWidth - used - SCROLLBAR_ALLOWANCE_PX)));
  return out;
}

const SIGNED_NUMBER = { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: "exceptZero" };
const SIGNED_PERCENT = { style: "percent", minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: "exceptZero" };

/** The `<perspective-viewer>` config of a view (sorted by the hidden display order; user sorts are reverted). */
export function viewConfig(table: string, columns: readonly string[], hostWidth: number): Record<string, unknown> {
  const widths = columnWidths(columns, hostWidth);
  const columns_config: Record<string, Record<string, unknown>> = {};
  for (const c of columns) {
    const cc: Record<string, unknown> = {};
    if (SIGNED_COLUMNS.has(c)) {
      cc["fg_mode"] = "color";
      cc["number_format"] = PERCENT_COLUMNS.has(c) ? SIGNED_PERCENT : SIGNED_NUMBER;
    }
    const w = widths[c];
    if (w !== undefined) cc["column_size_override"] = w;
    if (Object.keys(cc).length > 0) columns_config[c] = cc;
  }
  return {
    table,
    plugin: "Datagrid",
    settings: false,
    columns: [...columns],
    sort: [[ORDER_COLUMN, "asc"]],
    filter: [],
    group_by: [],
    split_by: [],
    columns_config,
    plugin_config: { edit_mode: "READ_ONLY" },
  };
}

/** The statement under the grid that explains rows without a value (null when every row has one). */
export function sourceStatement(rows: readonly IndexSnapshotRow[]): { lead: string; rest: string } | null {
  const missing = rows.filter((r) => !hasLevel(r));
  if (missing.length === 0) return null;
  const reasons = new Set(missing.map((r) => r.reason ?? r.state));
  if (missing.every((r) => r.state === "pending")) return { lead: "Loading index levels.", rest: "The first batch is on its way." };
  const parts: string[] = [];
  if (reasons.has("NO_SOURCE")) {
    // With personal use on, NO_SOURCE means that source does not carry the index (TOPIX): name it.
    if (rows.some((r) => r.personalUse && hasLevel(r))) {
      const names = missing.filter((r) => r.reason === "NO_SOURCE").map((r) => weiIndexById(r.instrument)?.name ?? r.instrument);
      parts.push(`the personal-use source does not carry ${names.join(", ")}`);
    } else parts.push("Turn on personal-use sources in host.toml for every index");
  }
  if (reasons.has("MISSING_CREDENTIAL")) parts.push("add a FRED key in KEYS for the S&P 500, Dow and Nasdaq-100 closes");
  if (reasons.has("VAULT_LOCKED")) parts.push("unlock the vault in KEYS for the FRED closes");
  if (reasons.has("RATE_LIMITED")) parts.push("the source is rate limited; Sentinel retries on its own");
  if (reasons.has("UPSTREAM") || reasons.has("PRODUCER_PARSE")) parts.push("the source did not answer; Sentinel retries on its own");
  if (reasons.has("NOT_KNOWN_AS_OF")) parts.push("some levels were captured after the as-of time");
  const rest = parts.length > 0 ? `${parts.join("; ")}.` : "Sentinel retries on its own.";
  return { lead: `${missing.length} ${missing.length === 1 ? "index has" : "indices have"} no level.`, rest: rest.charAt(0).toUpperCase() + rest.slice(1) };
}
