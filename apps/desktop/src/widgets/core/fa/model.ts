// FA model (vertical slice 2, brief §1): decodes one `fa.statements` table (sentinel-core
// `fa_statement_schema`, long form: one row per line × period) into line rows and period columns,
// and formats values and their D5 provenance. Pure: no DOM.
import { MINUS, fmtNumber } from "../../../ui/format";
import type { CellValue, ColumnDef } from "../data/arrow";
import { decodeRows } from "../data/arrow";

export type FaStatement = "income" | "balance" | "cash_flow";
export type FaFreq = "annual" | "quarterly";

export const FA_STATEMENTS: readonly { readonly id: FaStatement; readonly label: string }[] = [
  { id: "income", label: "Income" },
  { id: "balance", label: "Balance" },
  { id: "cash_flow", label: "Cash flow" },
];
export const FA_FREQS: readonly { readonly id: FaFreq; readonly label: string }[] = [
  { id: "annual", label: "Annual" },
  { id: "quarterly", label: "Quarterly" },
];

/** How much history the panel asks for: the default window, a longer one, or every stored period. */
export type FaSpan = "default" | "more" | "all";
export const FA_SPANS: readonly FaSpan[] = ["default", "more", "all"];

/** The `periods` request param of a span: `5`/`10` fiscal years, `8`/`16` quarters, or `all`. */
export function spanPeriods(freq: FaFreq, span: FaSpan): string {
  if (span === "all") return "all";
  if (freq === "annual") return span === "default" ? "5" : "10";
  return span === "default" ? "8" : "16";
}

/** Segmented labels of the spans for a frequency: `5Y | 10Y | All`, `8Q | 16Q | All`. */
export function spanItems(freq: FaFreq): { id: FaSpan; label: string }[] {
  const unit = freq === "annual" ? "Y" : "Q";
  return [
    { id: "default", label: `${spanPeriods(freq, "default")}${unit}` },
    { id: "more", label: `${spanPeriods(freq, "more")}${unit}` },
    { id: "all", label: "All" },
  ];
}

const c = (name: string, type: ColumnDef["type"], nullable = false): ColumnDef => ({ name, type, nullable });

/** The `fa.statements` columns (sentinel-core `fundamentals::arrow::fa_statement_schema`). */
export const FA_STATEMENT_COLUMNS: readonly ColumnDef[] = [
  c("line_id", "utf8"),
  c("line_label", "utf8"),
  c("line_order", "u32"),
  c("period_label", "utf8"),
  c("period_order", "u32"),
  c("fiscal_year", "u16"),
  c("fiscal_period", "utf8"),
  c("period_end", "utf8"),
  c("value", "f64", true),
  c("unit", "utf8", true),
  c("form", "utf8", true),
  c("vintage_id", "utf8", true),
  c("known_at_utc", "utf8", true),
  c("known_at_basis", "utf8", true),
  c("formula", "utf8", true),
  c("derived", "bool"),
  c("source_known_at_utc", "utf8", true),
];

export interface FaCell {
  readonly value: number;
  readonly unit: string | null;
  readonly form: string | null;
  readonly vintageId: string | null;
  readonly knownAtUtc: string | null;
  readonly knownAtBasis: string | null;
  /** The source's own publication instant (audit value), when stored; never later than `knownAtUtc`. */
  readonly sourcePublishedUtc: string | null;
  readonly formula: string | null;
  readonly derived: boolean;
}

export interface FaPeriod {
  readonly label: string;
  readonly fiscalYear: number;
  readonly fiscalPeriod: string;
  readonly periodEnd: string;
}

export interface FaLine {
  readonly id: string;
  readonly label: string;
  /** One slot per period column (oldest first); null where the line has no value. */
  readonly cells: readonly (FaCell | null)[];
}

export interface FaTable {
  /** Oldest first, so the newest period is the right-most column. */
  readonly periods: readonly FaPeriod[];
  readonly lines: readonly FaLine[];
  /** The reporting currency of the currency-valued cells (`USD`, `BRL`), null when none has a value. */
  readonly currency: string | null;
  /** The latest `known_at` of any cell (the table's freshness), null when the table is empty. */
  readonly latestKnownAtUtc: string | null;
}

const str = (v: CellValue | undefined): string | null => (typeof v === "string" && v !== "" ? v : null);
const num = (v: CellValue | undefined): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** Decodes the long-form batch. Rows without a line or period order are dropped (schema break). */
export function decodeStatement(buffer: ArrayBuffer): FaTable {
  const rows = decodeRows(buffer);
  const periods = new Map<number, FaPeriod>();
  const lines = new Map<number, { id: string; label: string; cells: Map<number, FaCell> }>();
  for (const r of rows) {
    const lineOrder = num(r.line_order);
    const periodOrder = num(r.period_order);
    if (lineOrder === null || periodOrder === null) continue;
    if (!periods.has(periodOrder)) {
      periods.set(periodOrder, {
        label: str(r.period_label) ?? "",
        fiscalYear: num(r.fiscal_year) ?? 0,
        fiscalPeriod: str(r.fiscal_period) ?? "",
        periodEnd: str(r.period_end) ?? "",
      });
    }
    let line = lines.get(lineOrder);
    if (line === undefined) {
      line = { id: str(r.line_id) ?? "", label: str(r.line_label) ?? "", cells: new Map() };
      lines.set(lineOrder, line);
    }
    const value = num(r.value);
    if (value !== null) {
      line.cells.set(periodOrder, {
        value,
        unit: str(r.unit),
        form: str(r.form),
        vintageId: str(r.vintage_id),
        knownAtUtc: str(r.known_at_utc),
        knownAtBasis: str(r.known_at_basis),
        sourcePublishedUtc: str(r.source_known_at_utc),
        formula: str(r.formula),
        derived: r.derived === true,
      });
    }
  }
  const periodOrders = [...periods.keys()].sort((a, b) => a - b);
  const outLines: FaLine[] = [...lines.entries()]
    .sort(([a], [b]) => a - b)
    .map(([, l]) => ({ id: l.id, label: l.label, cells: periodOrders.map((o) => l.cells.get(o) ?? null) }));
  let currency: string | null = null;
  let latest: string | null = null;
  let latestMs = Number.NEGATIVE_INFINITY;
  for (const l of outLines) {
    for (const cell of l.cells) {
      if (cell === null) continue;
      if (currency === null && unitKind(cell.unit) === "currency") currency = cell.unit;
      const ms = cell.knownAtUtc === null ? Number.NaN : Date.parse(cell.knownAtUtc);
      if (Number.isFinite(ms) && ms > latestMs) {
        latestMs = ms;
        latest = cell.knownAtUtc;
      }
    }
  }
  return { periods: periodOrders.map((o) => periods.get(o) as FaPeriod), lines: outLines, currency, latestKnownAtUtc: latest };
}

export type UnitKind = "currency" | "per_share" | "shares";

/** `USD` → currency, `USD/shares` → per share, `shares` → shares. */
export function unitKind(unit: string | null): UnitKind {
  if (unit === null) return "currency";
  const u = unit.toLowerCase();
  if (u === "shares" || u === "share") return "shares";
  if (u.endsWith("/shares") || u.endsWith("/share")) return "per_share";
  return "currency";
}

/** The table value text: currency and share counts in millions (1 decimal), per-share values with
 *  2 decimals. Negative values carry the U+2212 minus. */
export function formatFaValue(cell: FaCell): string {
  return unitKind(cell.unit) === "per_share" ? fmtNumber(cell.value, { dp: 2 }) : fmtNumber(cell.value / 1e6, { dp: 1 });
}

/** The exact value with its unit, for the tooltip: "391,035,000,000 USD", "6.08 USD/share". */
function exactText(cell: FaCell): string {
  const kind = unitKind(cell.unit);
  const unit = cell.unit === null ? "" : kind === "per_share" ? ` ${cell.unit.replace(/\/shares?$/i, "/share")}` : ` ${cell.unit}`;
  const v = kind === "per_share" ? fmtNumber(cell.value, { dp: 4 }).replace(/0{1,2}$/, "") : fmtNumber(cell.value, { dp: 0 });
  return `${v}${unit}`;
}

/** Plain-language name of a stored `known_at_basis` (SPEC-0029 literals). */
const BASIS: Readonly<Record<string, string>> = {
  source_instant: "filing acceptance time",
  source_date_next_day: "day after the filing date",
  source_precision_unspecified: "source date",
  capture_time: "first capture",
  capture_floor: "first capture",
};

/** D5 tooltip of one cell: value, form + vintage, known_at (with its basis), and the formula of a
 *  derived cell. */
export function cellTooltip(line: FaLine, period: FaPeriod, cell: FaCell): string {
  const parts = [`${line.label} · ${period.label} (period end ${period.periodEnd})`, exactText(cell)];
  if (cell.derived) {
    parts.push(`Derived: ${cell.formula ?? "formula unknown"}`);
    if (cell.vintageId !== null) parts.push(`Inputs ${cell.vintageId}`);
  } else {
    const form = cell.form ?? "Filing";
    parts.push(cell.vintageId === null ? form : `${form} · vintage ${cell.vintageId}`);
  }
  parts.push(...knownAtLines(cell));
  return parts.join("\n");
}

/** The cell's source name for the tooltip, from its form (`DFP`/`ITR` are CVM filings). */
function publisherOf(cell: FaCell): string | null {
  if (cell.form === null || cell.derived) return null;
  return /^(DFP|ITR)/i.test(cell.form) ? "CVM" : "SEC";
}

/** `known_at` is never earlier than Sentinel's capture for capture-bounded sources (D3), so the
 *  source's own publication time and Sentinel's first capture are shown on separate lines. A time
 *  earlier than `known_at` is only ever labelled as the source's publication, never as "known at". */
function knownAtLines(cell: FaCell): string[] {
  const known = cell.knownAtUtc;
  if (known === null) return [];
  const captured = cell.knownAtBasis === "capture_time" || cell.knownAtBasis === "capture_floor";
  const pub = cell.sourcePublishedUtc;
  const earlier = pub !== null && Date.parse(pub) < Date.parse(known);
  if (captured || earlier) {
    const lines: string[] = [];
    if (earlier) lines.push(`Published by ${publisherOf(cell) ?? "the source"}: ${pub}`);
    lines.push(`In Sentinel since: ${known}`);
    return lines;
  }
  const basis = cell.knownAtBasis === null ? "" : ` (${BASIS[cell.knownAtBasis] ?? cell.knownAtBasis})`;
  return [`Known at ${known}${basis}`];
}

/** Unit caption under the toolbar: "USD millions · per-share values in USD · as restated". */
export function unitCaption(table: FaTable): string {
  const ccy = table.currency;
  const hasPerShare = table.lines.some((l) => l.cells.some((x) => x !== null && unitKind(x.unit) === "per_share"));
  const hasShares = table.lines.some((l) => l.cells.some((x) => x !== null && unitKind(x.unit) === "shares"));
  const parts = [ccy === null ? "Millions" : `${ccy} millions`];
  if (hasPerShare) parts.push(ccy === null ? "per-share values as reported" : `per share in ${ccy}`);
  if (hasShares) parts.push("shares in millions");
  parts.push("latest known values (as restated)");
  return parts.join(" · ");
}

/** CSV of the table (export): label column then one column per period, values in the table's units. */
export function statementCsv(table: FaTable, csvText: (s: string) => string): string {
  const head = ["line", ...table.periods.map((p) => p.label)].map(csvText).join(",");
  const rows = table.lines.map((l) =>
    [csvText(l.label), ...l.cells.map((x) => (x === null ? "" : formatFaValue(x).replace(/,/g, "").replace(MINUS, "-")))].join(","),
  );
  return `${head}\n${rows.join("\n")}\n`;
}
