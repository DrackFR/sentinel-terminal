// DES derived numbers (SPEC-0008 §4.3, §4.4.1; SPEC-0011 §4.8.4 last paragraph). Pure: no DOM.
// The price-mixed rows (Market Cap, EV, P/Sales, P/Book, EV/R, EV/EBITDA, Trl P/E, Fwd P/E,
// Trl Yld, Fwd Yld) are computed from the `ref.snapshot` amounts (major unit) and the live price
// (quote unit), after converting the price with `minorUnit(ccy).k`. EV = market cap + net_debt.
// Every cell carries its D5 provenance tooltip: formula, inputs, sourceProvider and known_at.
import { MINUS, fmtCompact, fmtNumber, fmtPct } from "../../../ui/format";
import type { ProfileRow, SnapshotRow } from "../data/datasets";
import { minorUnit, toMajorPrice } from "../data/units";

export const MISSING = "—";
export const QUOTE_CCY_UNKNOWN = "Quote currency unknown";
export const NOT_REPORTED = "Not reported by the source";
/** Reason for an absent snapshot amount when `ref.snapshot` itself failed. */
export const SNAPSHOT_UNAVAILABLE = "Snapshot unavailable";
/** Tooltip of a rail / Stats value whose dataset failed (reject or no row). */
export const SNAPSHOT_UNAVAILABLE_TIP = "Snapshot unavailable: the data source did not return it.";
export const PROFILE_UNAVAILABLE_TIP = "Profile unavailable: the data source did not return it.";
/** Vertical slice 2: B3 listings have no share count yet (Shares Out, Market Cap, P/S, P/B, EV, EV/R). */
export const B3_SHARES_TIP = "B3 share count not captured yet";

/** The currency of a snapshot amount's unit: `USD` and the per-share `USD/shares` are both USD. */
export function unitCurrency(unit: string): string {
  return unit.replace(/\/shares?$/i, "");
}

/** The price the derived rows use, in its quote unit. */
export interface PriceInput {
  readonly value: number | null;
  /** Quote currency, case-sensitive (`GBp` = pence). */
  readonly ccy: string | null;
  /** sourceProvider of the price (e.g. "demo"). */
  readonly source: string;
  /** "live quote" or "last close". */
  readonly label: string;
  /** known_at of the price (D5): the quote's updatedAtUtc, or the last priced bar's time; null when unknown. */
  readonly knownAtUtc: string | null;
}

/** "(live quote, source demo, known at 2026-12-07T15:45:01Z)" — the price's provenance. */
function priceProvenance(price: PriceInput): string {
  const known = price.knownAtUtc === null ? "" : `, known at ${price.knownAtUtc}`;
  return `(${price.label}, source ${price.source}${known})`;
}

export interface Cell {
  readonly value: number | null;
  readonly text: string;
  readonly tooltip: string;
  /** True when the value is missing (rendered faint). */
  readonly missing: boolean;
}

export type DerivedId = "market_cap" | "ev" | "p_sales" | "p_book" | "ev_ebitda" | "ev_r" | "trl_pe" | "fwd_pe" | "trl_yld" | "fwd_yld";

export const DERIVED_IDS: readonly DerivedId[] = ["market_cap", "ev", "p_sales", "p_book", "ev_ebitda", "ev_r", "trl_pe", "fwd_pe", "trl_yld", "fwd_yld"];

export const DERIVED_FORMULA: Readonly<Record<DerivedId, string>> = {
  market_cap: "Market Cap = Price × Shares Out",
  ev: "EV = Market Cap + Net Debt",
  p_sales: "P/Sales = Market Cap ÷ Revenue TTM",
  p_book: "P/Book = Market Cap ÷ Book Value",
  ev_ebitda: "EV/EBITDA = EV ÷ EBITDA TTM",
  ev_r: "EV/R = EV ÷ Revenue TTM",
  trl_pe: "Trl P/E = Price ÷ EPS TTM",
  fwd_pe: "Fwd P/E = Price ÷ EPS Fwd",
  trl_yld: "Trl Yld = DPS TTM ÷ Price × 100",
  fwd_yld: "Fwd Yld = DPS Fwd ÷ Price × 100",
};

const FIELD_LABEL: Readonly<Record<string, string>> = {
  shares_out: "Shares Out",
  revenue_ttm: "Revenue TTM",
  book_value: "Book Value",
  ebitda_ttm: "EBITDA TTM",
  net_debt: "Net Debt",
  eps_ttm: "EPS TTM",
  eps_fwd: "EPS Fwd",
  dps_ttm: "DPS TTM",
  dps_fwd: "DPS Fwd",
};

const plainFmt = new Intl.NumberFormat("en-US", { maximumFractionDigits: 6 });

/** Grouped number with only the digits it needs: 2345 -> "2,345", 23.45 -> "23.45". */
export function fmtPlain(v: number): string {
  return plainFmt.format(v);
}

const isNum = (v: number | null | undefined): v is number => typeof v === "number" && Number.isFinite(v);

const amountFmt = new Intl.NumberFormat("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const exactFmt = new Intl.NumberFormat("en-US", { maximumFractionDigits: 2 });
const AMOUNT_UNITS: readonly (readonly [number, string])[] = [
  [1e12, "T"],
  [1e9, "B"],
  [1e6, "M"],
  [1e3, "K"],
];
const sign = (v: number): string => (v < 0 ? MINUS : "");

/** A derived currency amount, compact with two decimals: 5,075,200,000,000 -> "5.08T", 23,450,000 -> "23.45M". */
export function fmtAmount(v: number): string {
  const a = Math.abs(v);
  for (const [n, u] of AMOUNT_UNITS) {
    // The unit whose rounded mantissa is at least 1 (999,996 -> "1.00M", never "1,000.00K").
    if (Number((a / n).toFixed(2)) >= 1) return `${sign(v)}${amountFmt.format(a / n)}${u}`;
  }
  return fmtNumber(v, { dp: 0 });
}

/** The exact derived amount for the tooltip: 23,450,000 -> "23,450,000" (at most 2 decimals). */
export function fmtExactAmount(v: number): string {
  return `${sign(v)}${exactFmt.format(Math.abs(v))}`;
}

/** "Price 2,345 GBp = 23.45 GBP" (minor unit) or "Price 208 USD" (major unit); null when unknown. */
export function priceConversionText(price: number | null, ccy: string | null): string | null {
  if (!isNum(price)) return null;
  const major = toMajorPrice(price, ccy);
  if (major === null) return null;
  const head = `Price ${fmtPlain(price)} ${ccy ?? ""}`;
  return major.k === 1 ? head : `${head} = ${fmtPlain(major.value)} ${major.ccy}`;
}

function sourceText(row: SnapshotRow): string {
  return row.knownAtUtc === null ? `source ${row.source}` : `source ${row.source}, known at ${row.knownAtUtc}`;
}

/** Tooltip fragment for one snapshot amount. */
function amountText(field: string, row: SnapshotRow | undefined, absent: string, reason?: string): string {
  const label = FIELD_LABEL[field] ?? field;
  if (reason !== undefined && (row === undefined || !isNum(row.value))) return `${label} missing: ${reason}`;
  if (row === undefined) return `${label} missing: ${absent}`;
  if (!isNum(row.value)) return `${label} missing: ${row.source}`;
  const unit = row.unit === null || row.unit === "shares" ? "" : ` ${row.unit}`;
  return `${label} ${fmtPlain(row.value)}${unit} (${sourceText(row)})`;
}

/** A missing value ("—", faint) with its reason as the tooltip. */
/** Shown instead of "—" while the issuer's first filings sync is still running (the data is on its way). */
export const LOADING = "Loading…";
export const LOADING_TIP = "Loading: waiting for this issuer's filings to be fetched.";

/** A value that does not exist yet because its source is still being fetched (rendered faint). */
export function loadingCell(): Cell {
  return { value: null, text: LOADING, tooltip: LOADING_TIP, missing: true };
}

export function missing(tooltip: string): Cell {
  return { value: null, text: MISSING, tooltip, missing: true };
}

interface Inputs {
  readonly major: { readonly value: number; readonly ccy: string } | null;
  readonly priceLine: string;
}

/**
 * Every derived row for a price and the snapshot rows. Rows whose inputs are missing render "—"
 * with a tooltip naming the missing input and its provenance; an unknown quote currency renders
 * "—" with "Quote currency unknown" on every row. `absent` is the reason given for an amount the
 * snapshot has no row for (SNAPSHOT_UNAVAILABLE when `ref.snapshot` itself failed). `reasons` names
 * why a given amount is missing when that is known for the listing (e.g. B3_SHARES_TIP).
 */
export function deriveRows(
  price: PriceInput,
  snapshot: ReadonlyMap<string, SnapshotRow>,
  absent: string = NOT_REPORTED,
  reasons: Readonly<Record<string, string>> = {},
): Readonly<Record<DerivedId, Cell>> {
  const out = {} as Record<DerivedId, Cell>;
  if (minorUnit(price.ccy) === null) {
    for (const id of DERIVED_IDS) out[id] = missing(QUOTE_CCY_UNKNOWN);
    return out;
  }
  const conv = priceConversionText(price.value, price.ccy);
  const major = isNum(price.value) ? toMajorPrice(price.value, price.ccy) : null;
  const inputs: Inputs = {
    major: major === null ? null : { value: major.value, ccy: major.ccy },
    priceLine: conv === null ? `Price missing (${price.label})` : `${conv} ${priceProvenance(price)}`,
  };
  const amount = (field: string): number | null => {
    const r = snapshot.get(field);
    return r !== undefined && isNum(r.value) ? r.value : null;
  };
  /** The amount's unit must be the price's major currency (shares have no currency; a per-share
   *  amount such as `USD/shares` is in its currency). */
  const unitClash = (field: string): string | null => {
    const r = snapshot.get(field);
    if (r === undefined || r.unit === null || r.unit === "shares" || inputs.major === null) return null;
    return unitCurrency(r.unit) === inputs.major.ccy ? null : `${FIELD_LABEL[field] ?? field} is in ${r.unit}, the price in ${inputs.major.ccy}`;
  };
  const build = (
    id: DerivedId,
    fields: readonly string[],
    usesPrice: boolean,
    compute: () => number | null,
    fmt: (v: number) => string,
    nm?: () => string | null,
    exact?: (v: number) => string,
  ): Cell => {
    const parts = [DERIVED_FORMULA[id]];
    if (usesPrice) parts.push(inputs.priceLine);
    for (const f of fields) parts.push(amountText(f, snapshot.get(f), absent, reasons[f]));
    const tooltip = parts.join(" · ");
    for (const f of fields) {
      const clash = unitClash(f);
      if (clash !== null) return missing(`${tooltip} · ${clash}`);
    }
    if (usesPrice && inputs.major === null) return missing(tooltip);
    for (const f of fields) if (amount(f) === null) return missing(tooltip);
    const why = nm?.() ?? null;
    if (why !== null) return missing(`${tooltip} · ${why}`);
    const v = compute();
    if (!isNum(v)) return missing(tooltip);
    return { value: v, text: fmt(v), tooltip: exact === undefined ? tooltip : `${tooltip} · ${exact(v)}`, missing: false };
  };
  const ccy = inputs.major?.ccy ?? "";
  const px = (): number => inputs.major?.value ?? Number.NaN;
  const mcap = (): number | null => {
    const s = amount("shares_out");
    return s === null || inputs.major === null ? null : inputs.major.value * s;
  };
  const ev = (): number | null => {
    const m = mcap();
    const d = amount("net_debt");
    return m === null || d === null ? null : m + d;
  };
  const positive = (field: string, label: string) => (): string | null => {
    const v = amount(field);
    return v !== null && v <= 0 ? `Not meaningful: ${label} ≤ 0` : null;
  };
  const ratio = (v: number): string => fmtNumber(v, { dp: 2 });
  const times = (v: number): string => `${fmtNumber(v, { dp: 2 })}x`;
  const pct = (v: number): string => fmtPct(v, 2);

  // Amounts show compact ("23.45M GBP"); the exact value is in the tooltip ("Market Cap 23,450,000 GBP").
  const exactLine = (label: string) => (v: number): string => `${label} ${fmtExactAmount(v)} ${ccy}`;
  out.market_cap = build("market_cap", ["shares_out"], true, mcap, (v) => `${fmtAmount(v)} ${ccy}`, undefined, exactLine("Market Cap"));
  out.ev = build("ev", ["shares_out", "net_debt"], true, ev, (v) => `${fmtAmount(v)} ${ccy}`, undefined, exactLine("EV"));
  out.p_sales = build("p_sales", ["shares_out", "revenue_ttm"], true, () => div(mcap(), amount("revenue_ttm")), ratio, positive("revenue_ttm", "Revenue TTM"));
  out.p_book = build("p_book", ["shares_out", "book_value"], true, () => div(mcap(), amount("book_value")), ratio, positive("book_value", "Book Value"));
  out.ev_ebitda = build("ev_ebitda", ["shares_out", "net_debt", "ebitda_ttm"], true, () => div(ev(), amount("ebitda_ttm")), ratio, positive("ebitda_ttm", "EBITDA TTM"));
  out.ev_r = build("ev_r", ["shares_out", "net_debt", "revenue_ttm"], true, () => div(ev(), amount("revenue_ttm")), ratio, positive("revenue_ttm", "Revenue TTM"));
  out.trl_pe = build("trl_pe", ["eps_ttm"], true, () => div(px(), amount("eps_ttm")), times, positive("eps_ttm", "EPS TTM"));
  out.fwd_pe = build("fwd_pe", ["eps_fwd"], true, () => div(px(), amount("eps_fwd")), times, positive("eps_fwd", "EPS Fwd"));
  out.trl_yld = build("trl_yld", ["dps_ttm"], true, () => {
    const d = div(amount("dps_ttm"), px());
    return d === null ? null : d * 100;
  }, pct);
  out.fwd_yld = build("fwd_yld", ["dps_fwd"], true, () => {
    const d = div(amount("dps_fwd"), px());
    return d === null ? null : d * 100;
  }, pct);
  return out;
}

function div(a: number | null, b: number | null): number | null {
  if (!isNum(a) || !isNum(b) || b === 0) return null;
  return a / b;
}

// ---------------------------------------------------------------------------------------------
// Rows shown as served (SPEC-0011 §4.8.4: "every other row is shown as served").

export type ServedFormat = "compact" | "pct" | "num2" | "text" | "int";

function servedTooltip(row: SnapshotRow): string {
  const parts = [`Source ${row.source}`];
  if (row.knownAtUtc !== null) parts.push(`known at ${row.knownAtUtc}`);
  if (row.formula !== null) parts.push(`formula ${row.formula}`);
  return parts.join(" · ");
}

/** A `ref.snapshot` row as served. A missing value shows "—" with the row's source as the reason. */
export function servedCell(row: SnapshotRow | undefined, format: ServedFormat): Cell {
  if (row === undefined) return missing(NOT_REPORTED);
  if (format === "text") {
    if (row.text === null || row.text === "") return missing(row.source);
    return { value: null, text: row.text, tooltip: servedTooltip(row), missing: false };
  }
  if (!isNum(row.value)) return missing(row.source);
  const v = row.value;
  const text = format === "compact" ? fmtCompact(v) : format === "pct" ? fmtPct(v, 2) : format === "int" ? fmtNumber(v, { dp: 0 }) : fmtNumber(v, { dp: 2 });
  return { value: v, text, tooltip: servedTooltip(row), missing: false };
}

/** A `ref.profile` field as served. */
export function profileCell(profile: ProfileRow | null, value: string | number | null, format: "text" | "int" = "text"): Cell {
  if (profile === null) return missing(NOT_REPORTED);
  const tip = `Source ${profile.source} · known at ${profile.knownAtUtc}`;
  if (value === null || value === "") return missing(`${NOT_REPORTED} (${profile.source})`);
  const text = typeof value === "number" ? (format === "int" ? fmtNumber(value, { dp: 0 }) : String(value)) : value;
  return { value: typeof value === "number" ? value : null, text, tooltip: tip, missing: false };
}

/** Stats card price: "2,345.00 GBp" (quote unit with its code). */
export function priceCell(price: PriceInput, digits: number): Cell {
  if (!isNum(price.value)) return missing(`Price missing (${price.label})`);
  const code = price.ccy ?? "";
  const conv = priceConversionText(price.value, price.ccy);
  const tip = [`Price ${priceProvenance(price)}`, ...(conv === null ? [QUOTE_CCY_UNKNOWN] : [conv])].join(" · ");
  return { value: price.value, text: `${fmtNumber(price.value, { dp: digits })}${code === "" ? "" : ` ${code}`}`, tooltip: tip, missing: false };
}
