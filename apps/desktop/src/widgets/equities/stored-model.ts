// Pure decoders and formatters of the equities batch H storage datasets (served from the issuer's
// stored SEC/CVM filings and the listing's stored daily bars, never fetched by the UI):
// `cf.filings`, `cf.view` and `ra.ratios` (the `fa_statement` long form), `kpi.summary` and
// `stat.returns`. A missing value stays null and shows as `—`. No DOM.
import { DASH, fmtNumber } from "../../ui/format";
import { decodeTable, type Row } from "../monitors/data/arrow";
import type { FaCell, FaLine, FaPeriod } from "../core/fa/model";

export const DATASET_CF_FILINGS = "cf.filings";
export const DATASET_CF_VIEW = "cf.view";
export const DATASET_RA_RATIOS = "ra.ratios";
export const DATASET_KPI_SUMMARY = "kpi.summary";
export const DATASET_STAT_RETURNS = "stat.returns";

/** The host's personal-use schema label (`sentinel.use_class`). */
export const USE_CLASS_KEY = "sentinel.use_class";

const str = (v: Row[string] | undefined): string | null => (typeof v === "string" && v !== "" ? v : null);
const num = (v: Row[string] | undefined): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** `true` when the batch carries a value from a personal-use source (e.g. Yahoo closes). */
export function personalUseOf(buffer: ArrayBuffer): boolean {
  return decodeTable(buffer).metadata.get(USE_CLASS_KEY) === "personal_use";
}

// ---- metric cells (cf.view / ra.ratios) ------------------------------------------------------------------

/** The metric value text by its unit: `%` and `x` with one decimal, prices and per-share values with
 *  two, money in millions. */
export function formatMetric(cell: FaCell): string {
  const u = cell.unit ?? "";
  if (u === "%") return `${fmtNumber(cell.value, { dp: 1 })}%`;
  if (u === "x") return `${fmtNumber(cell.value, { dp: 1 })}x`;
  if (u === "price" || /\/shares?$/i.test(u)) return fmtNumber(cell.value, { dp: 2 });
  return fmtNumber(cell.value / 1e6, { dp: 1 });
}

/** D5 tooltip of a metric cell: the value, its formula, the inputs' filing and when it was known. */
export function metricTooltip(line: FaLine, period: FaPeriod, cell: FaCell): string {
  const parts = [`${line.label} · ${period.label} (period end ${period.periodEnd})`, formatMetric(cell)];
  if (cell.formula !== null) parts.push(cell.formula);
  if (cell.form !== null) parts.push(cell.vintageId === null ? cell.form : `${cell.form} · ${cell.vintageId}`);
  if (cell.knownAtUtc !== null) parts.push(`Known at ${cell.knownAtUtc}`);
  return parts.join("\n");
}

// ---- cf.filings ------------------------------------------------------------------------------------------

export interface Filing {
  readonly vintageId: string;
  readonly form: string;
  readonly source: string;
  readonly periodEnd: string | null;
  readonly periodLabel: string | null;
  readonly knownAtUtc: string;
  readonly knownAtBasis: string | null;
  readonly sourceKnownAtUtc: string | null;
  /** When the source published it: its own stamp when earlier than our capture, else the capture. */
  readonly publishedUtc: string;
  readonly facts: number;
  readonly amendment: boolean;
}

const earlierUtc = (a: string, b: string | null): string => (b !== null && Date.parse(b) < Date.parse(a) ? b : a);

export function decodeFilings(buffer: ArrayBuffer): Filing[] {
  return decodeTable(buffer)
    .rows.map((r) => {
      const knownAtUtc = str(r["known_at_utc"]) ?? "";
      const sourceKnownAtUtc = str(r["source_known_at_utc"]);
      return {
        vintageId: str(r["vintage_id"]) ?? "",
        form: str(r["form"]) ?? "",
        source: str(r["source"]) ?? "",
        periodEnd: str(r["period_end"]),
        periodLabel: str(r["period_label"]),
        knownAtUtc,
        knownAtBasis: str(r["known_at_basis"]),
        sourceKnownAtUtc,
        publishedUtc: earlierUtc(knownAtUtc, sourceKnownAtUtc),
        facts: num(r["facts"]) ?? 0,
        amendment: r["amendment"] === true,
      };
    })
    .filter((f) => f.form !== "" && f.knownAtUtc !== "");
}

/** `sec_edgar` → SEC EDGAR, `cvm_dados_abertos` → CVM. */
export const sourceName = (s: string): string => (s === "sec_edgar" ? "SEC EDGAR" : s === "cvm_dados_abertos" ? "CVM" : s);

// ---- kpi.summary -----------------------------------------------------------------------------------------

export interface Kpi {
  readonly group: string;
  readonly id: string;
  readonly label: string;
  readonly value: number | null;
  readonly unit: string | null;
  readonly basis: string | null;
  readonly knownAtUtc: string | null;
  readonly formula: string | null;
  readonly note: string | null;
}

export const KPI_GROUPS: readonly { readonly id: string; readonly title: string }[] = [
  { id: "valuation", title: "Valuation" },
  { id: "size", title: "Size" },
  { id: "growth", title: "Growth" },
  { id: "profitability", title: "Profitability" },
  { id: "returns", title: "Returns" },
  { id: "balance", title: "Balance sheet" },
];

export function decodeKpis(buffer: ArrayBuffer): Kpi[] {
  return decodeTable(buffer).rows.map((r) => ({
    group: str(r["group"]) ?? "",
    id: str(r["metric_id"]) ?? "",
    label: str(r["label"]) ?? "",
    value: num(r["value"]),
    unit: str(r["unit"]),
    basis: str(r["basis"]),
    knownAtUtc: str(r["known_at_utc"]),
    formula: str(r["formula"]),
    note: str(r["note"]),
  }));
}

export function formatKpi(k: Kpi): string {
  if (k.value === null) return DASH;
  return formatMetric({ value: k.value, unit: k.unit, form: null, vintageId: null, knownAtUtc: null, knownAtBasis: null, sourcePublishedUtc: null, formula: null, derived: true });
}

// ---- stat.returns ----------------------------------------------------------------------------------------

export interface WindowStat {
  readonly id: string;
  readonly label: string;
  readonly covered: boolean;
  readonly startDate: string | null;
  readonly endDate: string | null;
  readonly observations: number;
  readonly totalReturn: number | null;
  readonly cagr: number | null;
  readonly annReturn: number | null;
  readonly annVol: number | null;
  readonly sharpe: number | null;
  readonly sortino: number | null;
  readonly skew: number | null;
  readonly kurtosis: number | null;
  readonly maxDrawdown: number | null;
  readonly mddPeak: string | null;
  readonly mddTrough: string | null;
  readonly var95: number | null;
  readonly var99: number | null;
  readonly cvar95: number | null;
  readonly bestDay: number | null;
  readonly bestDate: string | null;
  readonly worstDay: number | null;
  readonly worstDate: string | null;
  readonly upDays: number | null;
  readonly excluded: number;
}

export interface SplitLike {
  readonly date: string;
  readonly ratio: number;
}

export function decodeStats(buffer: ArrayBuffer): { windows: WindowStat[]; splits: SplitLike[] } {
  const rows = decodeTable(buffer).rows;
  const windows = rows
    .filter((r) => r["kind"] === "window")
    .map((r) => ({
      id: str(r["window"]) ?? "",
      label: str(r["label"]) ?? "",
      covered: r["covered"] === true,
      startDate: str(r["start_date"]),
      endDate: str(r["end_date"]),
      observations: num(r["observations"]) ?? 0,
      totalReturn: num(r["total_return"]),
      cagr: num(r["cagr"]),
      annReturn: num(r["ann_return"]),
      annVol: num(r["ann_vol"]),
      sharpe: num(r["sharpe"]),
      sortino: num(r["sortino"]),
      skew: num(r["skew"]),
      kurtosis: num(r["kurtosis"]),
      maxDrawdown: num(r["max_drawdown"]),
      mddPeak: str(r["mdd_peak"]),
      mddTrough: str(r["mdd_trough"]),
      var95: num(r["var95"]),
      var99: num(r["var99"]),
      cvar95: num(r["cvar95"]),
      bestDay: num(r["best_day"]),
      bestDate: str(r["best_date"]),
      worstDay: num(r["worst_day"]),
      worstDate: str(r["worst_date"]),
      upDays: num(r["up_days"]),
      excluded: num(r["excluded"]) ?? 0,
    }));
  const splits = rows
    .filter((r) => r["kind"] === "split_like")
    .map((r) => ({ date: str(r["date"]) ?? "", ratio: num(r["ratio"]) ?? Number.NaN }))
    .filter((s) => s.date !== "" && Number.isFinite(s.ratio));
  return { windows, splits };
}

/** A split-like ratio as the split it looks like: 0.5 → `2:1`, 3 → `1:3`. */
export function splitText(ratio: number): string {
  const r = ratio < 1 ? 1 / ratio : ratio;
  const n = Math.round(r * 100) / 100;
  return ratio < 1 ? `${n}:1` : `1:${n}`;
}
