// The batch T boards (PersonalBB parity, FX and global flows): USD, LIQ, FLOW, FRD, FXFM, FXFC, BRMFX, SDRV, FEDS and
// the FX contributors of ALLQ. The host computes every value (`market.board`, S4: forwards, vol ranges, net
// liquidity, lexicon scores); these specs only name and format what it returns. FX boards take the panel's pair
// (`EURUSD`, `USDBRL=X`, `EUR/USD`) as their key.
import type { WidgetMountContext } from "../../registry/contracts";
import type { BoardSpec, Choice, ColDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));

/** Currencies the host serves for FX pairs. */
export const FX_CCYS = ["USD", "EUR", "GBP", "JPY", "CHF", "CAD", "AUD", "NZD", "MXN", "CNY", "BRL"] as const;

/** A served 6-letter pair in a typed or panel symbol (`EURUSD=X`, `EUR/USD`, `USDBRL Curncy`), or null. */
export function fxPairOf(text: string | undefined | null): string | null {
  const t = (text ?? "").trim().toUpperCase().split(/\s+/)[0] ?? "";
  const k = t.replace(/=X$/, "").replace(/[/-]/g, "");
  if (!/^[A-Z]{6}$/.test(k)) return null;
  const [b, q] = [k.slice(0, 3), k.slice(3)];
  const ok = (x: string): boolean => (FX_CCYS as readonly string[]).includes(x);
  return ok(b) && ok(q) && b !== q ? k : null;
}

const pairFromCtx = (ctx: WidgetMountContext): string | null => fxPairOf(ctx.symbolDisplay);
const PAIRS = opts("EURUSD", "USDBRL", "USDJPY", "GBPUSD", "USDCHF", "USDCAD", "AUDUSD", "NZDUSD", "USDMXN", "USDCNY", "EURBRL");
const YEARS = opts(["1Y", "1 year"], ["2Y", "2 years"], ["5Y", "5 years"], ["10Y", "10 years"]);

// -------------------------------------------------------------------------------------------------- USD

export const USD: BoardSpec = {
  board: "usd",
  className: "brd-usd",
  label: "Dollar monitor",
  what: "dollar series",
  provider: "bcb",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "View", options: opts(["*", "USD + BRL"]) },
  params: [
    { name: "years", label: "History", default: "5Y", options: YEARS },
    { name: "freq", label: "FX flow", default: "W", options: opts(["W", "Weekly"], ["M", "Monthly"]) },
  ],
  views: () => [
    {
      id: "summary",
      label: "Summary",
      table: "summary",
      columns: [
        c("name", "Series", "text", { width: "minmax(160px, 2fr)" }),
        c("date", "Date", "text"),
        c("last", "Last", "num", { dp: 4 }),
        c("chg_1w", "1W %", "signed", { tone: true }),
        c("chg_1m", "1M %", "signed", { tone: true }),
        c("chg_3m", "3M %", "signed", { tone: true }),
        c("chg_ytd", "YTD %", "signed", { tone: true }),
        c("chg_1y", "1Y %", "signed", { tone: true }),
        c("pctl", "Pctl", "num", { dp: 0 }),
      ],
    },
    { id: "history", label: "History", table: "history", columns: [c("date", "Date", "date"), c("broad", "Broad"), c("afe", "AFE"), c("eme", "EME"), c("ptax", "PTAX", "num", { dp: 4 })], chart: { y: "broad", label: "Broad dollar index (Fed)" } },
    { id: "vol", label: "Volatility", table: "vol", columns: [c("date", "Date", "date"), c("ptax", "PTAX", "num", { dp: 4 }), c("vol21", "Vol 21d %", "num", { dp: 1 }), c("vol63", "Vol 63d %", "num", { dp: 1 })], chart: { y: "vol21", label: "USD/BRL realized vol 21d (%)" } },
    { id: "flow", label: "FX flow", table: "flow", columns: [c("period", "Period", "date"), c("total", "Total (US$ mn)", "signed", { dp: 0, tone: true }), c("commercial", "Commercial", "signed", { dp: 0, tone: true }), c("financial", "Financial", "signed", { dp: 0, tone: true })], chart: { y: "total", label: "Contracted FX flow (US$ mn)" } },
    { id: "ddi", label: "DDI", table: "ddi" },
    { id: "cupom", label: "Cupom curve", table: "cupom", columns: [c("dc", "Days", "int"), c("rate", "Cupom %", "num", { dp: 2 }), c("clean", "Clean %", "num", { dp: 2 })] },
  ],
  notes: [
    { key: "broad_last", label: "Broad" },
    { key: "ptax_last", label: "PTAX" },
    { key: "vol21", label: "Vol 21d %" },
    { key: "vol21_pctl", label: "Vol pctl" },
    { key: "flow_12m", label: "Flow 12m (US$ mn)" },
    { key: "flow_ytd", label: "Flow YTD" },
    { key: "cupom_360", label: "Cupom 360d %" },
    { key: "fred", label: "FRED" },
    { key: "ddi", label: "DDI" },
  ],
  detail: () => "Fed broad dollar indices (FRED, your key) · BCB PTAX and contracted FX flow (SGS) · DDI cupom cambial: B3 futures via brapi Pro",
};

// -------------------------------------------------------------------------------------------------- LIQ

export const LIQ: BoardSpec = {
  board: "liq",
  className: "brd-liq",
  label: "Global liquidity",
  what: "liquidity series",
  provider: "fred",
  live: false,
  everyMs: 3_600_000,
  key: { default: "GLOBAL", label: "View", options: opts(["GLOBAL", "Global (Fed + money)"]) },
  params: [{ name: "years", label: "History", default: "5Y", options: YEARS }],
  views: () => [
    { id: "net", label: "Net liquidity", table: "net", columns: [c("date", "Date", "date"), c("walcl", "Fed assets", "num", { dp: 0 }), c("rrp", "RRP", "num", { dp: 0 }), c("tga", "TGA", "num", { dp: 0 }), c("net", "Net", "num", { dp: 0 })], chart: { y: "net", label: "Net liquidity = WALCL − RRP − TGA (US$ bn)" } },
    { id: "money", label: "Money supply", table: "money", columns: [c("date", "Month", "date"), c("m2_us", "M2 US"), c("m2_us_yoy", "M2 US YoY %", "signed", { tone: true }), c("m2_br", "M2 BR"), c("m2_br_yoy", "M2 BR YoY %", "signed", { tone: true }), c("m4_br", "M4 BR"), c("m4_br_yoy", "M4 BR YoY %", "signed", { tone: true })], chart: { y: "m2_us_yoy", label: "US M2 YoY (%)" } },
  ],
  notes: [
    { key: "date", label: "As of" },
    { key: "net", label: "Net (US$ bn)" },
    { key: "net_chg_4w", label: "4W Δ" },
    { key: "net_chg_13w", label: "13W Δ" },
    { key: "net_chg_52w", label: "52W Δ" },
    { key: "m2_us_yoy", label: "M2 US YoY" },
    { key: "m2_br_yoy", label: "M2 BR YoY" },
    { key: "fred", label: "FRED" },
  ],
  detail: () => "FRED H.4.1 assets, reverse repo, Treasury General Account, M2 (your key) · BCB SGS M2/M4",
};

// ------------------------------------------------------------------------------------------------- FLOW

export const FLOW: BoardSpec = {
  board: "flow",
  className: "brd-flow",
  label: "Flows: B3 investors and FX",
  what: "flows",
  provider: "b3_bdi",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "View", options: opts(["*", "Brazil"]) },
  params: [
    { name: "freq", label: "FX flow", default: "W", options: opts(["W", "Weekly"], ["M", "Monthly"]) },
    { name: "years", label: "History", default: "2Y", options: YEARS },
  ],
  views: () => [
    { id: "b3_mtd", label: "B3 month to date", table: "b3_mtd", columns: [c("investor", "Investor", "text"), c("buy", "Buy (R$)", "compact"), c("sell", "Sell (R$)", "compact"), c("net", "Net (R$)", "signed", { dp: 0, tone: true })] },
    { id: "b3_daily", label: "B3 daily", table: "b3_daily", chart: { y: "foreign", label: "Foreign net (R$)" } },
    { id: "b3_month", label: "B3 monthly", table: "b3_month" },
    { id: "fx", label: "FX flow", table: "fx", chart: { y: "total", label: "Contracted FX flow (US$ mn)" } },
  ],
  notes: [
    { key: "bulletin", label: "Bulletin" },
    { key: "cutoff", label: "Cutoff" },
    { key: "foreign_mtd_net", label: "Foreign MTD net (R$)" },
    { key: "fx_12m_total", label: "FX 12m (US$ mn)" },
    { key: "fx_ytd_total", label: "FX YTD (US$ mn)" },
    { key: "b3", label: "B3" },
  ],
  detail: () => "B3 Boletim Diário investor participation (cash equities, month to date per bulletin) · BCB SGS contracted FX flow",
};

// -------------------------------------------------------------------------------------------------- FRD

export const FRD: BoardSpec = {
  board: "frd",
  className: "brd-frd",
  label: "FX forwards",
  what: "forward points",
  provider: "fred",
  live: false,
  everyMs: 900_000,
  key: { default: "EURUSD", label: "Pair", options: PAIRS, placeholder: "EURUSD, USDBRL…", fromCtx: pairFromCtx },
  params: [
    { name: "spot", label: "Spot", default: "AUTO", options: opts(["AUTO", "Live if allowed"], ["OFFICIAL", "Official fixing"]) },
    { name: "date", label: "Broken date", default: "", placeholder: "YYYY-MM-DD" },
    { name: "from", label: "Fwd-fwd from", default: "", placeholder: "3M" },
    { name: "to", label: "to", default: "", placeholder: "1Y" },
  ],
  views: () => [
    { id: "forwards", label: "Forwards", table: "forwards", chart: { y: "points", label: "Forward points" } },
    { id: "curves", label: "Curves", table: "curves" },
  ],
  notes: [
    { key: "pair", label: "Pair" },
    { key: "spot", label: "Spot" },
    { key: "spot_source", label: "Spot source" },
    { key: "spot_at", label: "As of" },
    { key: "broken_days", label: "Broken days" },
    { key: "broken_outright", label: "Broken outright" },
    { key: "broken_points", label: "Broken pts" },
    { key: "fwdfwd_points", label: "Fwd-fwd pts" },
    { key: "method", label: "Method" },
    { key: "why", label: "Note" },
  ],
  detail: () => "Covered interest parity on official curves (FRED Treasury/OECD rates, BCB CDI) · indicative, not dealer quotes",
};

// ------------------------------------------------------------------------------------------------- FXFM

export const FXFM: BoardSpec = {
  board: "fxfm",
  className: "brd-fxfm",
  label: "FX probability ranges",
  what: "ranges",
  provider: "fred",
  live: false,
  everyMs: 900_000,
  key: { default: "USDBRL", label: "Pair", options: PAIRS, placeholder: "EURUSD, USDBRL…", fromCtx: pairFromCtx },
  params: [
    { name: "vol", label: "Vol", default: "HIST", options: opts(["HIST", "Realized 63d"], ["EWMA", "EWMA 0.94"], ["10", "10 %"], ["15", "15 %"], ["20", "20 %"]) },
    { name: "calc", label: "Probability", default: "", options: opts(["", "—"], ["ABOVE", "Above"], ["BELOW", "Below"], ["TOUCH", "Touch"]) },
    { name: "level", label: "Level", default: "", placeholder: "5.50" },
    { name: "horizon", label: "Days", default: "30", placeholder: "30" },
  ],
  views: () => [
    {
      id: "ranges",
      label: "Ranges",
      table: "ranges",
      columns: [c("horizon", "Horizon", "text"), c("days", "Days", "int"), c("forward", "Forward", "num", { dp: 4 }), c("lo1", "68% lo", "num", { dp: 4 }), c("hi1", "68% hi", "num", { dp: 4 }), c("lo2", "95% lo", "num", { dp: 4 }), c("hi2", "95% hi", "num", { dp: 4 }), c("lo3", "99% lo", "num", { dp: 4 }), c("hi3", "99% hi", "num", { dp: 4 })],
    },
    { id: "history", label: "History", table: "history", columns: [c("date", "Date", "date"), c("close", "Close", "num", { dp: 4 }), c("vol21", "Vol 21d %", "num", { dp: 1 }), c("vol63", "Vol 63d %", "num", { dp: 1 })], chart: { y: "close", label: "Official fixing" } },
  ],
  notes: [
    { key: "pair", label: "Pair" },
    { key: "spot", label: "Spot" },
    { key: "vol", label: "Vol %" },
    { key: "vol_source", label: "Vol source" },
    { key: "calc", label: "Question" },
    { key: "calc_prob", label: "Probability %" },
  ],
  detail: () => "Lognormal ranges around the covered-parity forward · a model, not a market-implied distribution",
};

// ------------------------------------------------------------------------------------------------- FXFC

export const FXFC: BoardSpec = {
  board: "fxfc",
  className: "brd-fxfc",
  label: "FX forecasts",
  what: "forecasts",
  provider: "bcb",
  live: false,
  everyMs: 3_600_000,
  key: { default: "USDBRL", label: "Pair", options: PAIRS, placeholder: "USDBRL, EURUSD…", fromCtx: pairFromCtx },
  params: [],
  views: () => [
    { id: "forecasts", label: "Forecasts", table: "forecasts", columns: [c("target", "Target", "text"), c("contributor", "Contributor", "text", { width: "minmax(160px, 2fr)" }), c("kind", "Kind", "text"), c("value", "Value", "num", { dp: 4 }), c("published", "Published", "text"), c("note", "Note", "text")] },
    { id: "survey_history", label: "Focus history", table: "survey_history", columns: [c("date", "Date", "date"), c("reference", "Year", "int"), c("median", "Median", "num", { dp: 4 }), c("min", "Min", "num", { dp: 4 }), c("max", "Max", "num", { dp: 4 })], chart: { y: "median", label: "Focus median" } },
    { id: "history", label: "Monthly history", table: "history", columns: [c("month", "Month", "date"), c("value", "Average", "num", { dp: 4 })], chart: { y: "value", label: "Monthly average" } },
  ],
  notes: [
    { key: "pair", label: "Pair" },
    { key: "spot", label: "Spot" },
    { key: "focus_this_year", label: "Focus this year" },
    { key: "focus_next_year", label: "Focus next year" },
    { key: "surveys", label: "Surveys" },
  ],
  detail: () => "BCB Focus survey (USD/BRL) · naive models (random walk, 12-month mean, momentum) · covered-parity forward for reference",
};

// ------------------------------------------------------------------------------------------------ BRMFX

export const BRMFX: BoardSpec = {
  board: "brmfx",
  className: "brd-brmfx",
  label: "brapi FX, crypto and macro",
  what: "instruments",
  provider: "brapi",
  live: true,
  everyMs: 120_000,
  key: { default: "FX", label: "Catalogue", options: opts(["FX", "Currencies"], ["CRYPTO", "Crypto"], ["MACRO", "Macro"]) },
  params: [
    { name: "q", label: "Search", default: "", placeholder: "USD, BTC…" },
    { name: "ccy", label: "Crypto in", default: "BRL", options: opts("BRL", "USD", "EUR") },
  ],
  views: (key) =>
    key === "MACRO"
      ? [{ id: "catalog", label: "Catalogue", table: "catalog" }]
      : [
          { id: "quotes", label: "Quotes", table: "quotes", columns: [c("id", "Instrument", "text"), c("name", "Name", "text", { width: "minmax(140px, 2fr)" }), c("price", "Price", "num", { dp: 4 }), c("bid", "Bid", "num", { dp: 4 }), c("ask", "Ask", "num", { dp: 4 }), c("change_pct", "Chg %", "signed", { tone: true }), c("market_cap", "Mkt cap", "compact")] },
          { id: "catalog", label: "Catalogue", table: "catalog" },
        ],
  notes: [
    { key: "catalogue", label: "Catalogue" },
    { key: "matches", label: "Matches" },
  ],
  detail: (_a, rows) => `${rows.length} rows · brapi Pro v2 (your key), indicative quotes`,
};

// ------------------------------------------------------------------------------------------------- SDRV

export const SDRV: BoardSpec = {
  board: "sdrv",
  className: "brd-sdrv",
  label: "Swap data repository",
  what: "swaps",
  provider: "dtcc",
  live: false,
  everyMs: 3_600_000,
  key: { default: "RATES", label: "Asset class", options: opts(["RATES", "Rates"], ["CREDIT", "Credit"], ["FX", "FX"]) },
  params: [{ name: "date", label: "Day", default: "", placeholder: "YYYY-MM-DD (default: last file)" }],
  views: () => [
    { id: "products", label: "Products", table: "products" },
    { id: "tenors", label: "Tenors", table: "tenors" },
    { id: "venues", label: "Venues", table: "venues" },
    { id: "tape", label: "Tape", table: "tape" },
  ],
  notes: [
    { key: "date", label: "File day" },
    { key: "trades", label: "Trades" },
    { key: "usd_bn", label: "Notional (US$ bn)" },
    { key: "capped", label: "Capped" },
  ],
  detail: () => "DTCC public dissemination (CFTC), end-of-day cumulative file · new trades less cancellations · capped notionals are floors",
};

// ------------------------------------------------------------------------------------------------- FEDS

export const FEDS: BoardSpec = {
  board: "feds",
  className: "brd-feds",
  label: "Fed sentiment",
  what: "documents",
  provider: "federalreserve",
  live: false,
  everyMs: 1_800_000,
  key: { default: "ALL", label: "Documents", options: opts(["ALL", "All"], ["STATEMENTS", "Statements"], ["MINUTES", "Minutes"], ["SPEECHES", "Speeches"], ["TESTIMONY", "Testimony"]) },
  params: [
    { name: "window", label: "Index window", default: "90", options: opts(["30", "30 days"], ["90", "90 days"], ["180", "180 days"]) },
    { name: "min_hits", label: "Min cues", default: "3", options: opts("1", "3", "5") },
  ],
  views: () => [
    {
      id: "documents",
      label: "Documents",
      table: "documents",
      columns: [c("date", "Date", "date"), c("kind", "Kind", "text"), c("title", "Title", "text", { width: "minmax(200px, 3fr)" }), c("score", "Score", "signed", { tone: true }), c("net_1000", "Net/1k", "signed", { dp: 1, tone: true }), c("hits", "Cues", "int"), c("cues", "Top cues", "text", { width: "minmax(200px, 3fr)" })],
    },
    { id: "index", label: "Index", table: "index", columns: [c("date", "Date", "date"), c("score", "Score", "signed", { tone: true }), c("rolling", "Rolling", "signed", { tone: true })], chart: { y: "rolling", label: "Rolling tone (+ hawkish / − dovish)" } },
    { id: "topics", label: "Topics", table: "topics", columns: [c("topic", "Topic", "text"), c("net", "Net weight", "signed", { tone: true })] },
  ],
  notes: [
    { key: "index", label: "Index" },
    { key: "last_statement", label: "Last statement" },
    { key: "documents", label: "Documents" },
    { key: "pending", label: "Pending" },
    { key: "lexicon", label: "Lexicon" },
  ],
  detail: () => "Federal Reserve Board feeds · transparent phrase lexicon with negation (−1 dovish … +1 hawkish) · not a policy forecast",
};

// --------------------------------------------------------------------------------------------- ALLQ FX

export const ALLQFX: BoardSpec = {
  board: "allqfx",
  className: "brd-allqfx",
  label: "All quotes (FX)",
  what: "contributors",
  provider: "official",
  live: true,
  everyMs: 60_000,
  key: { default: "EURUSD", label: "Pair", options: PAIRS, placeholder: "EURUSD, USDBRL…", fromCtx: pairFromCtx },
  params: [],
  views: () => [
    {
      id: "contributors",
      label: "Contributors",
      table: "contributors",
      columns: [c("source", "Source", "text", { width: "minmax(160px, 2fr)" }), c("kind", "Kind", "text"), c("bid", "Bid", "num", { dp: 5 }), c("ask", "Ask", "num", { dp: 5 }), c("mid", "Mid", "num", { dp: 5 }), c("spread_pips", "Spread (pips)", "num", { dp: 1 }), c("dev_bps", "vs comp. (bp)", "signed", { dp: 1, tone: true }), c("time", "As of", "text")],
    },
  ],
  notes: [
    { key: "pair", label: "Pair" },
    { key: "composite", label: "Composite (median)" },
  ],
  detail: () => "Market quotes (Yahoo: personal use, when enabled; brapi Pro indicative) and official fixings (ECB, Fed H.10, BCB PTAX)",
};
