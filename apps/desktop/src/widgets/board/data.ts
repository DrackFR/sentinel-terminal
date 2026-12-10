// C1 datasets of the batch K boards (`board.<board>`, PersonalBB parity: COMM, CT, CFVL, FUTOPT, OPTA, VXC, DSET,
// DEFI, COT, FG), served by the host's `market.board` through `fetch_dataset_arrow` (S4). One request returns one
// named table; the answer's source state, notes and table names ride the schema metadata `sentinel.status`.
// Pure apart from the hub call. Missing numbers stay null (shown as "—").
import type { DataHubClient } from "../../registry/contracts";
import { decodeTable, num, str, type Cell } from "../monitors/data/arrow";

export type Board =
  | "comm" | "ct" | "cfvl" | "futopt" | "opta" | "vxc" | "dset" | "defi" | "cot" | "fg"
  // Batch N (widgets/boardn).
  | "setor" | "mna" | "ratg" | "banks" | "govc" | "co2" | "attn"
  // Batch Q (widgets/quantq).
  | "fama" | "nefin"
  // Batch S (widgets/boards).
  | "swap" | "bond" | "td" | "deb" | "auct" | "cred" | "crpr" | "termp" | "trace"
  // Batch T (widgets/boardt; `allqfx` = the FX contributors of ALLQ).
  | "usd" | "liq" | "flow" | "fxfc" | "fxfm" | "frd" | "brmfx" | "sdrv" | "feds" | "allqfx"
  // Batch U (widgets/boardu).
  | "beco" | "cycl" | "ecfc" | "fedm" | "form" | "nowc" | "weif" | "wma"
  // Batch W (widgets/research).
  | "nsig" | "alrt" | "aiod" | "brief" | "bi"
  // Batch V (widgets/boardv).
  | "yasq" | "cdsw" | "swpm" | "tran" | "geo" | "map" | "tv"
  // 2026-12-10 finishing pass: OPOS (widgets/board, SPEC-0036) and BAS (widgets/monitors/bas, SPEC-0021).
  | "opos" | "bas";

export const datasetOf = (board: Board): string => `board.${board}`;

type Json = Record<string, unknown>;
const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);

export type BoardRow = Readonly<Record<string, number | string | null>>;

export interface BoardAnswer {
  readonly state: "live" | "eod" | "pending" | "unavailable";
  readonly reason: string | null;
  readonly source: string | null;
  readonly personalUse: boolean;
  readonly knownAtMs: number | null;
  readonly refreshing: boolean;
  readonly notes: Readonly<Record<string, string>>;
  /** Every table name of the answer. */
  readonly tables: readonly string[];
  /** The table these rows come from (null when the answer has none). */
  readonly table: string | null;
  readonly columns: readonly string[];
  readonly rows: readonly BoardRow[];
}

const cellOf = (v: Cell | undefined): number | string | null => num(v) ?? str(v);

export function decodeBoard(buffer: ArrayBuffer): BoardAnswer {
  const { rows, metadata } = decodeTable(buffer);
  let j: Json = {};
  try {
    const parsed: unknown = JSON.parse(metadata.get("sentinel.status") ?? "{}");
    if (typeof parsed === "object" && parsed !== null) j = parsed as Json;
  } catch {
    j = {};
  }
  const s = jStr(j["state"]);
  const notesRaw = j["notes"];
  const notes: Record<string, string> = {};
  if (typeof notesRaw === "object" && notesRaw !== null) {
    for (const [k, v] of Object.entries(notesRaw as Json)) if (typeof v === "string") notes[k] = v;
  }
  const tables = Array.isArray(j["tables"]) ? (j["tables"] as unknown[]).filter((t): t is string => typeof t === "string") : [];
  const columns = rows.length > 0 ? Object.keys(rows[0] ?? {}) : [];
  return {
    state: s === "live" || s === "eod" || s === "pending" ? s : "unavailable",
    reason: jStr(j["reason"]),
    source: jStr(j["source"]),
    personalUse: j["personal_use"] === true,
    knownAtMs: jNum(j["known_at_ms"]),
    refreshing: j["refreshing"] === true,
    notes,
    tables,
    table: jStr(j["table"]),
    columns,
    rows: rows.map((r) => {
      const out: Record<string, number | string | null> = {};
      for (const [k, v] of Object.entries(r)) out[k] = cellOf(v);
      return out;
    }),
  };
}

/** Queries one table of a board at "now" (Rule D3: the host withholds answers captured after the cutoff). */
export function queryBoard(
  hub: DataHubClient,
  board: Board,
  key: string,
  table: string | null,
  params: Readonly<Record<string, string>>,
  nowMs: number,
): Promise<ArrayBuffer> {
  const p: Record<string, string> = {};
  for (const [k, v] of Object.entries(params)) if (v.trim() !== "") p[k] = v;
  if (table !== null) p["table"] = table;
  return hub.queryArrowBatch({ kind: "dataset", dataset: datasetOf(board), key: key.trim() === "" ? "*" : key.trim(), params: p, asOfUtc: new Date(nowMs).toISOString() });
}

/** The host is still fetching (cold start, refresh, or an answer captured after the cutoff). */
export function unsettledBoard(a: BoardAnswer): boolean {
  return a.refreshing || a.state === "pending" || a.reason === "NOT_KNOWN_AS_OF";
}

/**
 * Long-form `(series, label, period, value, forecast)` rows → one row per series with one column per period (the
 * last `maxPeriods` periods across every series, ascending). Forecast periods are listed in `forecast`.
 */
export function pivotLong(
  rows: readonly BoardRow[],
  maxPeriods = 24,
): { readonly periods: readonly string[]; readonly forecast: ReadonlySet<string>; readonly rows: readonly BoardRow[] } {
  const periods = new Set<string>();
  const forecast = new Set<string>();
  const bySeries = new Map<string, Record<string, number | string | null>>();
  for (const r of rows) {
    const series = typeof r["series"] === "string" ? r["series"] : null;
    const period = typeof r["period"] === "string" ? r["period"] : null;
    if (series === null || period === null) continue;
    periods.add(period);
    if (r["forecast"] === 1) forecast.add(period);
    const row = bySeries.get(series) ?? { series, label: r["label"] ?? null, frequency: r["frequency"] ?? null };
    row[`p:${period}`] = typeof r["value"] === "number" ? r["value"] : null;
    bySeries.set(series, row);
  }
  const sorted = [...periods].sort().slice(-maxPeriods);
  return { periods: sorted, forecast, rows: [...bySeries.values()] };
}
