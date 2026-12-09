// C1 dataset access: ids, frozen Arrow schemas (SPEC-0011 §4.8.4), request helper and typed
// decoders. Reference datasets are small; nulls stay null on every path. Pure: no DOM.
import type { DataHubClient, DatasetArrowQuery } from "../../../registry/contracts";
import type { CellValue, ColumnDef, PlainRow } from "./arrow";
import { decodeRows } from "./arrow";

export const DATASET_PROFILE = "ref.profile";
export const DATASET_SNAPSHOT = "ref.snapshot";
export const DATASET_EPS = "est.eps";
export const DATASET_RATINGS = "est.ratings";
export const DATASET_SESSION_REF = "mkt.session_ref";
/** Vertical slice 2: one financial statement (params `statement`, `freq`), served live only (no
 *  demo fixture), long form in the sentinel-core `fa_statement_schema` (see `fa/model.ts`). */
export const DATASET_FA_STATEMENTS = "fa.statements";

export type CoreDatasetId =
  | typeof DATASET_PROFILE
  | typeof DATASET_SNAPSHOT
  | typeof DATASET_EPS
  | typeof DATASET_RATINGS
  | typeof DATASET_SESSION_REF;

const c = (name: string, type: ColumnDef["type"], nullable = false): ColumnDef => ({ name, type, nullable });

/** The exact SPEC-0011 §4.8.4 column lists (order, Arrow type, nullability). */
export const DATASET_SCHEMAS: Readonly<Record<CoreDatasetId, readonly ColumnDef[]>> = {
  [DATASET_PROFILE]: [
    c("figi", "utf8"),
    c("name", "utf8"),
    c("asset_class", "utf8"),
    c("exchange_mic", "utf8", true),
    c("currency", "utf8", true),
    c("website", "utf8", true),
    c("address", "utf8", true),
    c("ceo", "utf8", true),
    c("description", "utf8", true),
    c("employees", "u32", true),
    c("fiscal_year_end_month", "u8", true),
    c("isin", "utf8", true),
    c("lei", "utf8", true),
    c("lei_parent_reported", "bool", true),
    c("cik", "utf8", true),
    c("cnpj", "utf8", true),
    c("opendata_id", "utf8", true),
    c("source", "utf8"),
    c("known_at_utc", "utf8"),
  ],
  [DATASET_SNAPSHOT]: [
    c("figi", "utf8"),
    c("field", "utf8"),
    c("value", "f64", true),
    c("text", "utf8", true),
    c("unit", "utf8", true),
    c("source", "utf8"),
    c("known_at_utc", "utf8", true),
    c("formula", "utf8", true),
  ],
  [DATASET_EPS]: [
    c("figi", "utf8"),
    c("period", "utf8"),
    c("period_end", "utf8"),
    c("report_date", "utf8", true),
    c("eps_mean", "f64", true),
    c("currency", "utf8"),
    c("analysts", "u16", true),
    c("source", "utf8"),
    c("known_at_utc", "utf8"),
  ],
  [DATASET_RATINGS]: [
    c("figi", "utf8"),
    c("firm", "utf8"),
    c("analyst", "utf8", true),
    c("rating", "utf8"),
    c("target_prev", "f64", true),
    c("target_new", "f64", true),
    c("currency", "utf8", true),
    c("action_ts_utc", "utf8"),
    c("source", "utf8"),
  ],
  [DATASET_SESSION_REF]: [
    c("instrument", "utf8"),
    c("session_date", "utf8"),
    c("prev_close", "f64"),
    c("open", "f64", true),
    c("ytd_base", "f64"),
    c("hi_52w", "f64", true),
    c("lo_52w", "f64", true),
    c("avg_vol_10d", "f64", true),
    c("close_5d", "f64", true),
    c("close_1m", "f64", true),
  ],
};

/** `ref.snapshot` field ids, in §4.8.4 order. */
export const SNAPSHOT_FIELDS = [
  "float_shares",
  "insiders_pct",
  "institutions_pct",
  "shares_out",
  "revenue_ttm",
  "book_value",
  "ebitda_ttm",
  "net_debt",
  "eps_ttm",
  "eps_fwd",
  "dps_ttm",
  "dps_fwd",
  "yld_5y_avg_pct",
  "payout_ratio_pct",
  "ex_div_date",
  "div_date",
  "beta",
  "short_pct_float",
  "short_ratio_days",
] as const;
export type SnapshotField = (typeof SNAPSHOT_FIELDS)[number];

export interface ProfileRow {
  readonly figi: string;
  readonly name: string;
  readonly assetClass: string;
  readonly exchangeMic: string | null;
  readonly currency: string | null;
  readonly website: string | null;
  readonly address: string | null;
  readonly ceo: string | null;
  readonly description: string | null;
  readonly employees: number | null;
  readonly fiscalYearEndMonth: number | null;
  readonly isin: string | null;
  readonly lei: string | null;
  readonly leiParentReported: boolean | null;
  readonly cik: string | null;
  readonly cnpj: string | null;
  readonly opendataId: string | null;
  readonly source: string;
  readonly knownAtUtc: string;
  /** Vertical slice 2 trailing columns, read by name (absent from the demo fixtures): the SEC SIC
   *  description or the CVM sector, and the SIC code (US). */
  readonly sector: string | null;
  readonly sic: string | null;
}

export interface SnapshotRow {
  readonly figi: string;
  readonly field: string;
  readonly value: number | null;
  readonly text: string | null;
  readonly unit: string | null;
  readonly source: string;
  readonly knownAtUtc: string | null;
  readonly formula: string | null;
}

export interface EpsRow {
  readonly figi: string;
  readonly period: string;
  readonly periodEnd: string;
  readonly reportDate: string | null;
  readonly epsMean: number | null;
  readonly currency: string;
  readonly analysts: number | null;
  readonly source: string;
  readonly knownAtUtc: string;
}

export interface RatingRow {
  readonly figi: string;
  readonly firm: string;
  readonly analyst: string | null;
  readonly rating: string;
  readonly targetPrev: number | null;
  readonly targetNew: number | null;
  readonly currency: string | null;
  readonly actionTsUtc: string;
  readonly source: string;
}

export interface SessionRefRow {
  readonly instrument: string;
  readonly sessionDate: string;
  readonly prevClose: number | null;
  readonly open: number | null;
  readonly ytdBase: number | null;
  readonly hi52w: number | null;
  readonly lo52w: number | null;
  readonly avgVol10d: number | null;
  readonly close5d: number | null;
  readonly close1m: number | null;
}

/** Build the canonical C1 request. */
export function datasetQuery(dataset: string, key: string, params: Readonly<Record<string, string>>, asOfUtc: string): DatasetArrowQuery {
  return { kind: "dataset", dataset, key, params, asOfUtc };
}

/** True for an expected "no source yet" answer: the hub has no C1 dataset backend yet (v0.1:
 *  `not_ready` on `fetch_dataset_arrow`), or storage is still opening (`not_ready`). Not an error,
 *  so callers log it below warn level; every other rejection is a real failure. */
export function isNotReady(err: unknown): boolean {
  return typeof err === "object" && err !== null && (err as { kind?: unknown }).kind === "not_ready";
}

/** Request a C1 dataset through the hub (or the DEMO adapter wrapping it). */
export function queryDataset(
  hub: DataHubClient,
  dataset: string,
  key: string,
  params: Readonly<Record<string, string>>,
  asOfUtc: string,
): Promise<ArrayBuffer> {
  return hub.queryArrowBatch(datasetQuery(dataset, key, params, asOfUtc));
}

/** Canonical FIGI-list key: sorted, deduplicated, at most 500, joined by `,` (§4.8.4). */
export function figiListKey(figis: readonly string[]): string {
  const uniq = [...new Set(figis)].sort();
  if (uniq.length > 500) throw new RangeError(`figiListKey: ${uniq.length} FIGIs exceed the 500-item key limit`);
  return uniq.join(",");
}

const str = (v: CellValue | undefined): string | null => (typeof v === "string" ? v : null);
const req = (v: CellValue | undefined): string => (typeof v === "string" ? v : "");
const num = (v: CellValue | undefined): number | null => (typeof v === "number" && !Number.isNaN(v) ? v : null);
const bool = (v: CellValue | undefined): boolean | null => (typeof v === "boolean" ? v : null);

function profileOf(r: PlainRow): ProfileRow {
  return {
    figi: req(r.figi),
    name: req(r.name),
    assetClass: req(r.asset_class),
    exchangeMic: str(r.exchange_mic),
    currency: str(r.currency),
    website: str(r.website),
    address: str(r.address),
    ceo: str(r.ceo),
    description: str(r.description),
    employees: num(r.employees),
    fiscalYearEndMonth: num(r.fiscal_year_end_month),
    isin: str(r.isin),
    lei: str(r.lei),
    leiParentReported: bool(r.lei_parent_reported),
    cik: str(r.cik),
    cnpj: str(r.cnpj),
    opendataId: str(r.opendata_id),
    source: req(r.source),
    knownAtUtc: req(r.known_at_utc),
    sector: str(r.sector),
    sic: str(r.sic),
  };
}

/** The single `ref.profile` row, or null for an empty response. */
export function decodeProfile(buffer: ArrayBuffer): ProfileRow | null {
  const first = decodeRows(buffer)[0];
  return first === undefined ? null : profileOf(first);
}

export function decodeSnapshot(buffer: ArrayBuffer): SnapshotRow[] {
  return decodeRows(buffer).map((r) => ({
    figi: req(r.figi),
    field: req(r.field),
    value: num(r.value),
    text: str(r.text),
    unit: str(r.unit),
    source: req(r.source),
    knownAtUtc: str(r.known_at_utc),
    formula: str(r.formula),
  }));
}

export function decodeEps(buffer: ArrayBuffer): EpsRow[] {
  return decodeRows(buffer).map((r) => ({
    figi: req(r.figi),
    period: req(r.period),
    periodEnd: req(r.period_end),
    reportDate: str(r.report_date),
    epsMean: num(r.eps_mean),
    currency: req(r.currency),
    analysts: num(r.analysts),
    source: req(r.source),
    knownAtUtc: req(r.known_at_utc),
  }));
}

export function decodeRatings(buffer: ArrayBuffer): RatingRow[] {
  return decodeRows(buffer).map((r) => ({
    figi: req(r.figi),
    firm: req(r.firm),
    analyst: str(r.analyst),
    rating: req(r.rating),
    targetPrev: num(r.target_prev),
    targetNew: num(r.target_new),
    currency: str(r.currency),
    actionTsUtc: req(r.action_ts_utc),
    source: req(r.source),
  }));
}

/** `mkt.session_ref` rows. Non-null columns still decode to null if a producer breaks the schema. */
export function decodeSessionRef(buffer: ArrayBuffer): SessionRefRow[] {
  return decodeRows(buffer).map((r) => ({
    instrument: req(r.instrument),
    sessionDate: req(r.session_date),
    prevClose: num(r.prev_close),
    open: num(r.open),
    ytdBase: num(r.ytd_base),
    hi52w: num(r.hi_52w),
    lo52w: num(r.lo_52w),
    avgVol10d: num(r.avg_vol_10d),
    close5d: num(r.close_5d),
    close1m: num(r.close_1m),
  }));
}

/** Snapshot rows by field id (first row wins). */
export function snapshotByField(rows: readonly SnapshotRow[]): ReadonlyMap<string, SnapshotRow> {
  const out = new Map<string, SnapshotRow>();
  for (const r of rows) if (!out.has(r.field)) out.set(r.field, r);
  return out;
}
