// The batch V boards (PersonalBB parity, maps, trade and pricers): YASQ, CDSW, SWPM (theoretical values on the B3
// pré curve, the FRED Treasury curve or a typed flat rate), TRAN (CVM IPE call filings), GEO (GDELT news flow) and
// MAP (IMF PortWatch chokepoints). The host prices, fetches and filters every value (`market.board`, S4); these specs
// only name and format what it returns.
import type { BoardAnswer, BoardRow } from "../board/data";
import type { BoardSpec, Choice, ColDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));
const https = (v: number | string | null | undefined): string | null => (typeof v === "string" && v.startsWith("https://") ? v : null);

const CURVE_VIEW = {
  id: "curve",
  label: "Curve",
  table: "curve",
  columns: [c("t", "Years", "num", { dp: 3 }), c("rate", "Rate % (annual)", "num", { dp: 4 })],
  chart: { y: "rate", label: "Curve" },
};
const CURVE_NOTES = [
  { key: "curve", label: "Curve" },
  { key: "curve_date", label: "Curve date" },
];

// ------------------------------------------------------------------------------------------------- YASQ

export const YASQ: BoardSpec = {
  board: "yasq",
  className: "brd-yasq",
  label: "Bond yield and spread",
  what: "bond value",
  provider: "b3_swap",
  live: false,
  everyMs: 300_000,
  key: { default: "LTN", label: "Bond", options: opts(["LTN", "LTN (BR zero)"], ["NTN-F", "NTN-F (BR fixed coupon)"], ["US", "US fixed coupon"]) },
  params: [
    { name: "curve", label: "Curve", default: "", options: opts(["", "Default (PRE / UST)"], ["PRE", "B3 pré"], ["UST", "US Treasuries"], ["FLAT", "Flat rate"]) },
    { name: "maturity", label: "Maturity", default: "", placeholder: "Maturity YYYY-MM-DD" },
    { name: "settle", label: "Settle", default: "", placeholder: "Settle YYYY-MM-DD" },
    { name: "rate", label: "Rate", default: "", placeholder: "Rate % (BR quote / flat curve)" },
    { name: "pu", label: "PU", default: "", placeholder: "PU (BR)" },
    { name: "coupon", label: "Coupon", default: "", placeholder: "Coupon % (US)" },
    { name: "price", label: "Price", default: "", placeholder: "Price % (US)" },
    { name: "ytm", label: "Yield", default: "", placeholder: "Yield % (US)" },
  ],
  views: () => [
    {
      id: "flows",
      label: "Cash flows",
      table: "flows",
      columns: (a: BoardAnswer) => [
        c("date", "Date", "text"),
        a.columns.includes("du") ? c("du", "DU", "int") : c("years", "Years", "num", { dp: 4 }),
        c("amount", "Amount", "num", { dp: 4 }),
        c("curve_rate", "Curve %", "num", { dp: 4 }),
        c("df", "DF", "num", { dp: 6 }),
        c("pv", "PV", "num", { dp: 4 }),
      ],
    },
    CURVE_VIEW,
  ],
  notes: [
    { key: "kind", label: "Bond" },
    { key: "maturity", label: "Maturity" },
    { key: "settle", label: "Settle" },
    { key: "clean", label: "Clean" },
    { key: "dirty", label: "Dirty" },
    { key: "accrued", label: "Accrued" },
    { key: "ytm", label: "Yield %" },
    { key: "theoretical_clean", label: "Theoretical clean" },
    { key: "theoretical_ytm", label: "Theoretical yield %" },
    { key: "z_spread_bp", label: "Z-spread (bp)" },
    { key: "modified_duration", label: "Mod. duration" },
    { key: "convexity", label: "Convexity" },
    { key: "dv01", label: "DV01" },
    { key: "price_unit", label: "Price unit" },
    ...CURVE_NOTES,
    { key: "label", label: "Note" },
  ],
  detail: (a) => a.notes["method"] ?? "",
};

// ------------------------------------------------------------------------------------------------- CDSW

export const CDSW: BoardSpec = {
  board: "cdsw",
  className: "brd-cdsw",
  label: "CDS valuation",
  what: "CDS value",
  provider: "fred_alfred",
  live: false,
  everyMs: 300_000,
  key: { default: "*", label: "CDS", options: opts(["*", "Single-name CDS (ISDA)"]) },
  params: [
    { name: "side", label: "Side", default: "BUY", options: opts(["BUY", "Buy protection"], ["SELL", "Sell protection"]) },
    { name: "tenor", label: "Tenor", default: "5", options: opts(["1", "1Y"], ["2", "2Y"], ["3", "3Y"], ["5", "5Y"], ["7", "7Y"], ["10", "10Y"]) },
    { name: "coupon_bp", label: "Coupon", default: "100", options: opts(["100", "100 bp"], ["500", "500 bp"], ["25", "25 bp"], ["1000", "1000 bp"]) },
    { name: "curve", label: "Curve", default: "", options: opts(["", "US Treasuries"], ["FLAT", "Flat rate"]) },
    { name: "spread_bp", label: "Spread", default: "", placeholder: "Spread bp" },
    { name: "upfront_pct", label: "Upfront", default: "", placeholder: "Upfront % (instead of spread)" },
    { name: "recovery", label: "Recovery", default: "", placeholder: "Recovery (0.4)" },
    { name: "notional", label: "Notional", default: "", placeholder: "Notional (10,000,000)" },
    { name: "rate", label: "Flat rate", default: "", placeholder: "Flat rate %" },
  ],
  views: () => [
    {
      id: "years",
      label: "Survival",
      table: "years",
      columns: [
        c("year", "Year", "int"),
        c("date", "Date", "text"),
        c("survival", "Survival %", "num", { dp: 2 }),
        c("default_cum", "Cum. default %", "num", { dp: 2 }),
        c("default_marginal", "Marginal default %", "num", { dp: 2 }),
        c("df", "DF", "num", { dp: 6 }),
      ],
      chart: { y: "survival", label: "Survival %" },
    },
    CURVE_VIEW,
  ],
  notes: [
    { key: "side", label: "Side" },
    { key: "maturity", label: "Maturity" },
    { key: "quoted_spread_bp", label: "Quoted spread (bp)" },
    { key: "par_spread_bp", label: "Par spread (bp)" },
    { key: "upfront_pct", label: "Upfront %" },
    { key: "upfront_amount", label: "Upfront amount" },
    { key: "clean_price", label: "Clean price" },
    { key: "accrued_days", label: "Accrued days" },
    { key: "accrued_amount", label: "Accrued" },
    { key: "cash_settlement", label: "Cash settlement" },
    { key: "cash_settle", label: "Cash settle date" },
    { key: "hazard_rate", label: "Hazard %" },
    { key: "default_prob_maturity", label: "Default prob. to maturity %" },
    { key: "rpv01", label: "RPV01" },
    { key: "cs01", label: "CS01" },
    { key: "ir01", label: "IR01" },
    { key: "jump_to_default", label: "Jump to default" },
    ...CURVE_NOTES,
    { key: "label", label: "Note" },
  ],
  detail: (a) => a.notes["model"] ?? "",
};

// ------------------------------------------------------------------------------------------------- SWPM

export const SWPM: BoardSpec = {
  board: "swpm",
  className: "brd-swpm",
  label: "Swap valuation",
  what: "swap value",
  provider: "b3_swap",
  live: false,
  everyMs: 300_000,
  key: { default: "DIPRE", label: "Swap", options: opts(["DIPRE", "DI × pré (B3)"], ["SOFR", "SOFR OIS"]) },
  params: [
    { name: "side", label: "Side", default: "PAY", options: opts(["PAY", "Pay fixed"], ["REC", "Receive fixed"]) },
    { name: "curve", label: "Curve", default: "", options: opts(["", "Default (PRE / UST)"], ["FLAT", "Flat rate"]) },
    { name: "maturity", label: "Maturity", default: "", placeholder: "Maturity YYYY-MM-DD (DI)" },
    { name: "tenor", label: "Tenor", default: "", placeholder: "Tenor years (SOFR)" },
    { name: "fixed", label: "Fixed", default: "", placeholder: "Fixed % (blank = par)" },
    { name: "notional", label: "Notional", default: "", placeholder: "Notional (10,000,000)" },
    { name: "rate", label: "Flat rate", default: "", placeholder: "Flat rate %" },
  ],
  views: () => [
    {
      id: "flows",
      label: "Cash flows",
      table: "flows",
      columns: [
        c("date", "Date", "text"),
        c("leg", "Leg", "text"),
        c("accrual", "Accrual", "num", { dp: 4 }),
        c("rate", "Rate %", "num", { dp: 4 }),
        c("amount", "Amount", "num", { dp: 2 }),
        c("df", "DF", "num", { dp: 6 }),
        c("pv", "PV", "signed", { dp: 2, tone: true }),
      ],
    },
    CURVE_VIEW,
  ],
  notes: [
    { key: "type", label: "Swap" },
    { key: "side", label: "Side" },
    { key: "notional", label: "Notional" },
    { key: "start", label: "Start" },
    { key: "maturity", label: "Maturity" },
    { key: "du", label: "DU" },
    { key: "fixed_rate", label: "Fixed %" },
    { key: "par_rate", label: "Par %" },
    { key: "pv", label: "PV" },
    { key: "dv01", label: "DV01" },
    { key: "fixed_leg_pv", label: "Fixed leg PV" },
    { key: "float_leg_pv", label: "Float leg PV" },
    ...CURVE_NOTES,
  ],
  detail: (a) => a.notes["method"] ?? "",
};

// ------------------------------------------------------------------------------------------------- TRAN

export const TRAN: BoardSpec = {
  board: "tran",
  className: "brd-tran",
  label: "Earnings-call filings",
  what: "call filings",
  provider: "cvm_ipe",
  live: false,
  everyMs: 3_600_000,
  key: { default: "PETR4", label: "Ticker", placeholder: "B3 ticker" },
  params: [{ name: "years", label: "Years", default: "3", options: opts(["1", "1 year"], ["3", "3 years"], ["6", "6 years"]) }],
  views: () => [
    {
      id: "filings",
      label: "Filings",
      table: "filings",
      columns: [
        c("filed", "Filed", "text"),
        c("period", "Period", "text"),
        c("subject", "Subject", "text", { width: "minmax(180px, 3fr)" }),
        c("kind", "Kind", "text"),
        c("type", "Type", "text"),
        c("match", "Match", "text"),
      ],
    },
  ],
  notes: [
    { key: "name", label: "Company" },
    { key: "cvm_code", label: "CVM code" },
    { key: "filings", label: "Filings" },
    { key: "explicit", label: "Named transcripts" },
    { key: "note", label: "Note" },
  ],
  detail: () => "Enter on a filing opens it at CVM.",
  open: (row: BoardRow) => https(row["link"]),
};

// -------------------------------------------------------------------------------------------------- GEO

export const GEO: BoardSpec = {
  board: "geo",
  className: "brd-geo",
  label: "Geopolitical news flow",
  what: "news flow",
  provider: "gdelt",
  live: false,
  everyMs: 1_800_000,
  key: {
    default: "*",
    label: "Theme",
    options: opts(
      ["*", "Geopolitical risk"],
      ["CONFLICT", "Armed conflict"],
      ["MILITARY", "Military"],
      ["SANCTIONS", "Sanctions"],
      ["TERROR", "Terrorism"],
      ["PROTEST", "Protest and unrest"],
      ["ELECTION", "Elections"],
      ["TRADE", "Trade disputes and tariffs"],
    ),
  },
  params: [{ name: "lang", label: "Language", default: "", options: opts(["", "English sources"], ["ALL", "All languages"]) }],
  views: () => [
    {
      id: "headlines",
      label: "Headlines",
      table: "headlines",
      columns: [
        c("seen", "Seen", "text"),
        c("title", "Headline", "text", { width: "minmax(200px, 4fr)" }),
        c("domain", "Source", "text"),
        c("country", "Country", "text"),
        c("language", "Language", "text"),
      ],
    },
    {
      id: "timeline",
      label: "Tone",
      table: "timeline",
      columns: [c("date", "Date", "text"), c("tone", "Tone", "signed", { dp: 2, tone: true }), c("volume", "Coverage %", "num", { dp: 4 })],
      chart: { y: "tone", label: "Average tone" },
    },
  ],
  notes: [
    { key: "theme", label: "Theme" },
    { key: "articles", label: "Headlines" },
    { key: "tone_7d", label: "Tone 7d" },
    { key: "tone_30d", label: "Tone 30d" },
    { key: "volume_7d", label: "Coverage 7d %" },
    { key: "volume_30d", label: "Coverage 30d %" },
    { key: "top_countries", label: "Covered most by" },
  ],
  detail: (a) => a.notes["note"] ?? "",
  open: (row: BoardRow) => https(row["url"]),
};

// -------------------------------------------------------------------------------------------------- MAP

export const MAP: BoardSpec = {
  board: "map",
  className: "brd-map",
  label: "Maritime chokepoints",
  what: "chokepoint transits",
  provider: "imf_portwatch",
  live: false,
  everyMs: 21_600_000,
  key: { default: "*", label: "Map", options: opts(["*", "Chokepoints (IMF PortWatch)"]) },
  params: [{ name: "id", label: "Chokepoint", default: "", placeholder: "Chokepoint id (blank = busiest)" }],
  views: () => [
    {
      id: "points",
      label: "Chokepoints",
      table: "points",
      columns: [
        c("name", "Chokepoint", "text", { width: "minmax(140px, 2fr)" }),
        c("avg7", "Vessels/day (7d)", "num", { dp: 1 }),
        c("chg_pct", "vs prior 28d %", "signed", { dp: 1, tone: true }),
        c("tanker7", "Tanker", "num", { dp: 1 }),
        c("container7", "Container", "num", { dp: 1 }),
        c("dry_bulk7", "Dry bulk", "num", { dp: 1 }),
        c("lat", "Lat", "num", { dp: 2 }),
        c("lon", "Lon", "num", { dp: 2 }),
        c("last", "Last", "text"),
        c("id", "Id", "text"),
      ],
    },
    {
      id: "history",
      label: "History",
      table: "history",
      columns: [
        c("date", "Date", "text"),
        c("total", "Total", "num", { dp: 0 }),
        c("ma7", "7d mean", "num", { dp: 1 }),
        c("container", "Container", "num", { dp: 0 }),
        c("tanker", "Tanker", "num", { dp: 0 }),
        c("dry_bulk", "Dry bulk", "num", { dp: 0 }),
      ],
      chart: { y: "total", label: "Vessels a day" },
    },
  ],
  notes: [
    { key: "chokepoints", label: "Chokepoints" },
    { key: "selected", label: "Selected" },
    { key: "latest", label: "Latest day" },
    { key: "lag_days", label: "Lag (days)" },
  ],
  detail: (a) => a.notes["note"] ?? "",
};
