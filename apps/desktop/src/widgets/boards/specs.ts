// The batch S boards (PersonalBB parity, Brazil rates and credit): SWAP, BOND, TD, DEB, AUCT, CRED, CRPR, TERMP and
// TRACE. The host computes every value (`market.board`, S4: curves, bond engine, spreads, ranks); these specs only
// name and format what it returns.
import type { BoardRow } from "../board/data";
import type { BoardSpec, Choice, ColDef, ViewDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));
const drillText = (col: string) => (row: BoardRow): string | null => (typeof row[col] === "string" ? row[col] : null);

// --------------------------------------------------------------------------------------------------- SWAP

export const SWAP: BoardSpec = {
  board: "swap",
  className: "brd-swap",
  label: "Swap rates",
  what: "swap vertices",
  provider: "b3_swap",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "View", options: opts(["*", "Standard tenors"], ["CURVE", "Every vertex"]) },
  params: [],
  views: (key): readonly ViewDef[] =>
    key.toUpperCase() === "CURVE"
      ? [
          {
            id: "curve",
            label: "Curve",
            table: "curve",
            columns: [c("years", "Years", "num", { dp: 2 }), c("dc", "Days", "int"), c("du", "Bus. days", "int"), c("pre", "Pré %", "num", { dp: 3 }), c("real", "Real %", "num", { dp: 3 }), c("bei", "Breakeven %", "num", { dp: 3 }), c("pre_1m", "Pré 1M ago %", "num", { dp: 3 })],
            chart: { y: "pre", label: "Pré % p.a." },
          },
        ]
      : [
          {
            id: "tenors",
            label: "Tenors",
            table: "tenors",
            columns: [
              c("tenor", "Tenor", "text"),
              c("pre", "Pré %", "num", { dp: 3 }),
              c("d1d", "1D (bp)", "signed", { dp: 1, tone: true }),
              c("d1w", "1W (bp)", "signed", { dp: 1, tone: true }),
              c("d1m", "1M (bp)", "signed", { dp: 1, tone: true }),
              c("real", "Real %", "num", { dp: 3 }),
              c("bei", "Breakeven %", "num", { dp: 3 }),
              c("du", "Bus. days", "int"),
              c("interp", "Interp.", "int"),
            ],
            chart: { y: "pre", label: "Pré % p.a." },
          },
        ],
  notes: [
    { key: "session", label: "Session" },
    { key: "compare_1d", label: "1D vs" },
    { key: "compare_1w", label: "1W vs" },
    { key: "compare_1m", label: "1M vs" },
    { key: "basis", label: "Basis" },
  ],
  detail: (_a, rows) => `${rows.length} rows · B3 Taxas de Mercado para Swaps (official): DI × pré and DI × IPCA · flat-forward interpolation on business days (interp. = 1) · breakeven = (1 + pré) / (1 + real) − 1`,
};

// --------------------------------------------------------------------------------------------------- BOND

export const BOND: BoardSpec = {
  board: "bond",
  className: "brd-bond",
  label: "Government bond pricer",
  what: "cash flows",
  provider: "engine",
  live: false,
  everyMs: 3_600_000,
  key: { default: "LTN", label: "Bond", options: opts(["LTN", "LTN (Prefixado)"], ["NTN-F", "NTN-F (Prefixado semestral)"], ["NTN-B", "NTN-B (IPCA+ semestral)"], ["NTN-B-P", "NTN-B Principal (IPCA+)"], ["LFT", "LFT (Selic)"]) },
  params: [
    { name: "maturity", label: "Maturity", default: "", placeholder: "YYYY-MM-DD (or year)" },
    { name: "year", label: "Year", default: "", placeholder: "Maturity year" },
    { name: "rate", label: "Rate %", default: "", placeholder: "Yield % p.a." },
    { name: "price", label: "Price", default: "", placeholder: "PU (LTN/NTN-F) or quote %" },
    { name: "settle", label: "Settle", default: "", placeholder: "YYYY-MM-DD (next business day)" },
    { name: "vna", label: "VNA", default: "", placeholder: "NTN-B / LFT VNA" },
  ],
  views: () => [
    { id: "flows", label: "Cash flows", table: "flows", columns: [c("date", "Date", "text"), c("du", "Bus. days", "int"), c("t", "Years", "num", { dp: 4 }), c("cf", "Cash flow", "num", { dp: 6 }), c("pv", "Present value", "num", { dp: 6 })] },
    { id: "scenarios", label: "Scenarios", table: "scenarios", columns: [c("bp", "Shift (bp)", "int"), c("rate", "Rate %", "num", { dp: 4 }), c("value", "Value", "num", { dp: 6 }), c("chg_pct", "Change %", "signedPct", { dp: 3, tone: true })] },
  ],
  notes: [
    { key: "kind", label: "Bond" },
    { key: "maturity", label: "Maturity" },
    { key: "settle", label: "Settle" },
    { key: "rate", label: "Rate %" },
    { key: "pu", label: "PU" },
    { key: "quote", label: "Quote %" },
    { key: "vna", label: "VNA" },
    { key: "du", label: "Bus. days" },
    { key: "macaulay", label: "Macaulay (y)" },
    { key: "modified", label: "Modified" },
    { key: "dv01", label: "DV01" },
    { key: "dv01_unit", label: "DV01 unit" },
  ],
  detail: () => "In-house STN engine (DU/252, ANBIMA holidays): rate truncated to 6, factors to 14, PU to 6, quote to 4 places · a price solves the rate",
};

// ----------------------------------------------------------------------------------------------------- TD

export const TD: BoardSpec = {
  board: "td",
  className: "brd-td",
  label: "Retail treasuries",
  what: "titles",
  provider: "brapi",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Title", placeholder: "All titles, or a tesouro-… symbol" },
  params: [{ name: "indexer", label: "Indexer", default: "", options: opts(["", "All"], ["prefixado", "Prefixado"], ["ipca", "IPCA+"], ["selic", "Selic"], ["igpm", "IGP-M+"]) }],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [
          {
            id: "titles",
            label: "Titles",
            table: "titles",
            columns: [
              c("name", "Title", "text", { width: "minmax(160px, 2fr)" }),
              c("kind", "Bond", "text"),
              c("maturity", "Maturity", "text"),
              c("buy_rate", "Buy %", "num", { dp: 2 }),
              c("sell_rate", "Sell %", "num", { dp: 2 }),
              c("buy_price", "Buy PU", "num", { dp: 2 }),
              c("sell_price", "Sell PU", "num", { dp: 2 }),
              c("engine_buy", "Engine buy", "num", { dp: 4 }),
              c("diff_buy", "Diff buy", "signed", { dp: 4 }),
              c("engine_sell", "Engine sell", "num", { dp: 4 }),
              c("diff_sell", "Diff sell", "signed", { dp: 4 }),
              c("implied_vna", "Implied VNA", "num", { dp: 6 }),
              c("min_investment", "Min. (1%)", "num", { dp: 2 }),
              c("symbol", "Symbol", "text"),
            ],
          },
        ]
      : [{ id: "history", label: "History", table: "history", columns: [c("date", "Date", "text"), c("buy_rate", "Buy %", "num", { dp: 2 }), c("sell_rate", "Sell %", "num", { dp: 2 }), c("buy_price", "Buy PU", "num", { dp: 2 }), c("sell_price", "Sell PU", "num", { dp: 2 })], chart: { y: "buy_rate", label: "Buy rate %" } }],
  notes: [
    { key: "base_date", label: "Base date" },
    { key: "titles", label: "Titles" },
    { key: "engine_check", label: "Engine check" },
    { key: "symbol", label: "Symbol" },
  ],
  detail: (a, rows) =>
    a.table === "titles"
      ? `${rows.length} titles · Tesouro Direto via brapi Pro (your key) · engine: buys D+1, sells D+0; prefixados within one cent, IPCA+/Selic engine quote % and implied VNA · activate a row for its history`
      : `${rows.length} days · Tesouro Direto via brapi Pro`,
  drill: drillText("symbol"),
};

// ---------------------------------------------------------------------------------------------------- DEB

export const DEB: BoardSpec = {
  board: "deb",
  className: "brd-deb",
  label: "Corporate debentures",
  what: "debentures",
  provider: "snd",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Debenture", placeholder: "All, or a code (PETR16…)" },
  params: [
    { name: "q", label: "Search", default: "", placeholder: "Issuer words or CNPJ" },
    { name: "index", label: "Index", default: "", options: opts(["", "All"], ["DI+", "DI +"], ["%DI", "% DI"], ["IPCA", "IPCA +"], ["PRE", "Prefixado"], ["IGPM", "IGP-M"]) },
    { name: "priced", label: "ANBIMA", default: "", options: opts(["", "All issues"], ["1", "Priced by ANBIMA"]) },
  ],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [
          {
            id: "debentures",
            label: "Issues",
            table: "debentures",
            columns: [
              c("code", "Code", "text"),
              c("issuer", "Issuer", "text", { width: "minmax(160px, 2fr)" }),
              c("coupon", "Coupon", "text"),
              c("index", "Index", "text"),
              c("maturity", "Maturity", "text"),
              c("outstanding", "Outstanding", "compact"),
              c("anbima_rate", "ANBIMA rate", "num", { dp: 4 }),
              c("anbima_pu", "PU", "num", { dp: 2 }),
              c("pct_par", "% par", "num", { dp: 2 }),
              c("duration_y", "Duration (y)", "num", { dp: 2 }),
              c("incentivized", "12.431", "text"),
            ],
          },
        ]
      : [{ id: "anbima", label: "ANBIMA days", table: "anbima", columns: [c("date", "Date", "text"), c("index_label", "Coupon", "text"), c("bid", "Bid", "num", { dp: 4 }), c("ask", "Ask", "num", { dp: 4 }), c("rate", "Indicative", "num", { dp: 4 }), c("pu", "PU", "num", { dp: 6 }), c("pct_par", "% par", "num", { dp: 2 }), c("duration", "Duration (bd)", "num", { dp: 0 }), c("ntnb_ref", "NTN-B ref.", "text")] }],
  notes: [
    { key: "issuer", label: "Issuer" },
    { key: "coupon", label: "Coupon" },
    { key: "maturity", label: "Maturity" },
    { key: "outstanding", label: "Outstanding" },
    { key: "incentivized", label: "Law 12.431" },
    { key: "found", label: "Found" },
    { key: "shown", label: "Shown" },
    { key: "anbima_date", label: "ANBIMA day" },
  ],
  detail: (_a, rows) => `${rows.length} rows · SND registered issues joined with ANBIMA indicative rates (official, last five business days online) · activate a row for its terms`,
  drill: drillText("code"),
};

// --------------------------------------------------------------------------------------------------- AUCT

const YEARS = { name: "years", label: "Window", default: "1", options: opts(["1", "1 year"], ["2", "2 years"], ["5", "5 years"]) };

export const AUCT: BoardSpec = {
  board: "auct",
  className: "brd-auct",
  label: "Government bond auctions",
  what: "auctions",
  provider: "fiscal_data",
  live: false,
  everyMs: 3_600_000,
  key: { default: "US", label: "Market", options: opts(["US", "US Treasury"], ["BR", "Tesouro Nacional"]) },
  params: [
    YEARS,
    { name: "type", label: "US type", default: "", options: opts(["", "All"], "Bill", "Note", "Bond", "TIPS", "FRN", "CMB") },
    { name: "side", label: "BR side", default: "", options: opts(["", "Sales"], ["ALL", "Sales, buybacks, exchanges"]) },
  ],
  views: (key): readonly ViewDef[] =>
    key.toUpperCase() === "BR"
      ? [
          {
            id: "auctions",
            label: "Auctions",
            table: "auctions",
            columns: [c("date", "Date", "text"), c("title", "Title", "text"), c("maturity", "Maturity", "text"), c("side", "Side", "text"), c("offered", "Offered", "compact"), c("accepted", "Accepted", "compact"), c("accept_pct", "Accepted %", "num", { dp: 1 }), c("avg_rate", "Avg rate %", "num", { dp: 4 }), c("avg_pu", "Avg PU", "num", { dp: 2 }), c("volume_mn", "R$ mn", "num", { dp: 1 }), c("edital", "Edital", "text")],
          },
          { id: "by_maturity", label: "By maturity", table: "by_maturity", columns: [c("year", "Year", "int"), c("title", "Title", "text"), c("volume_bn", "R$ bn", "num", { dp: 2 })] },
        ]
      : [
          {
            id: "results",
            label: "Results",
            table: "results",
            columns: [c("date", "Date", "text"), c("kind", "Type", "text"), c("term", "Term", "text"), c("bid_to_cover", "Bid/cover", "num", { dp: 2 }), c("high", "High %", "num", { dp: 3 }), c("median", "Median %", "num", { dp: 3 }), c("allotted_high", "At high %", "num", { dp: 1 }), c("indirect_pct", "Indirect %", "num", { dp: 1 }), c("direct_pct", "Direct %", "num", { dp: 1 }), c("dealer_pct", "Dealers %", "num", { dp: 1 }), c("accepted_bn", "Accepted (bn)", "num", { dp: 1 }), c("cusip", "CUSIP", "text")],
            chart: { y: "bid_to_cover", label: "Bid-to-cover" },
          },
          { id: "calendar", label: "Calendar", table: "calendar", columns: [c("date", "Date", "text"), c("kind", "Type", "text"), c("term", "Term", "text"), c("issue", "Issue", "text"), c("offering_bn", "Offering (bn)", "num", { dp: 1 })] },
        ],
  notes: [
    { key: "auctions", label: "Auctions" },
    { key: "upcoming", label: "Announced" },
    { key: "avg_bid_to_cover", label: "Avg bid/cover" },
    { key: "volume_bn", label: "Sold (R$ bn)" },
    { key: "since", label: "Since" },
  ],
  detail: (a, rows) =>
    a.source === "bcb"
      ? `${rows.length} rows · BCB Selic auctions (official) · Selic publishes no bids, so accepted / offered stands for coverage`
      : `${rows.length} rows · US Treasury Fiscal Data (official) · results known from the next morning (New York) · no tail (no when-issued yield)`,
};

// --------------------------------------------------------------------------------------------------- CRED

export const CRED: BoardSpec = {
  board: "cred",
  className: "brd-cred",
  label: "Credit spreads",
  what: "spreads",
  provider: "fred_alfred",
  live: false,
  everyMs: 3_600_000,
  key: { default: "US", label: "Market", options: opts(["US", "US (ICE BofA / Moody's)"], ["BR", "Brazil (ANBIMA debentures)"]) },
  params: [{ name: "years", label: "Window", default: "5", options: opts(["1", "1 year"], ["2", "2 years"], ["5", "5 years"], ["10", "10 years"]) }],
  views: (key): readonly ViewDef[] =>
    key.toUpperCase() === "BR"
      ? [
          { id: "classes", label: "Classes", table: "classes", columns: [c("label", "Class", "text", { width: "minmax(160px, 2fr)" }), c("n", "Issues", "int"), c("p25", "P25", "num", { dp: 3 }), c("median", "Median", "num", { dp: 3 }), c("p75", "P75", "num", { dp: 3 }), c("duration_y", "Duration (y)", "num", { dp: 2 })] },
          { id: "buckets", label: "Duration buckets", table: "buckets", columns: [c("class", "Class", "text"), c("bucket", "Duration", "text"), c("n", "Issues", "int"), c("median", "Median", "num", { dp: 3 })] },
          { id: "history", label: "History", table: "history", columns: [c("date", "Date", "text"), c("di_plus", "DI + spread", "num", { dp: 3 }), c("pct_di", "% DI", "num", { dp: 2 }), c("ipca", "IPCA + real", "num", { dp: 3 })], chart: { y: "di_plus", label: "DI + median spread % p.a." } },
        ]
      : [
          {
            id: "spreads",
            label: "Spreads",
            table: "spreads",
            columns: [c("label", "Series", "text", { width: "minmax(160px, 2fr)" }), c("date", "Date", "text"), c("last_bp", "Last (bp)", "num", { dp: 0 }), c("chg_1w", "1W", "signed", { dp: 0, tone: true }), c("chg_1m", "1M", "signed", { dp: 0, tone: true }), c("chg_3m", "3M", "signed", { dp: 0, tone: true }), c("min_bp", "Min", "num", { dp: 0 }), c("max_bp", "Max", "num", { dp: 0 }), c("pctl", "Pctl", "num", { dp: 0 }), c("z", "z", "signed", { dp: 2 }), c("error", "Error", "text"), c("series", "FRED id", "text")],
          },
          { id: "history", label: "History", table: "history", chart: { y: "bamlh0a0hym2", label: "US high yield OAS (bp)" } },
        ],
  notes: [
    { key: "years", label: "Window (y)" },
    { key: "unit", label: "Unit" },
    { key: "anbima_date", label: "ANBIMA day" },
    { key: "debentures", label: "Debentures" },
    { key: "basis", label: "Basis" },
    { key: "not_shown", label: "Not shown" },
  ],
  detail: (a, rows) =>
    a.source === "anbima"
      ? `${rows.length} rows · ANBIMA indicative debenture rates (official) by coupon class`
      : `${rows.length} rows · FRED (your key): ICE BofA option-adjusted spreads and Moody's yields over the 10-year Treasury · percentile and z over the window`,
};

// --------------------------------------------------------------------------------------------------- CRPR

export const CRPR: BoardSpec = {
  board: "crpr",
  className: "brd-crpr",
  label: "Sovereign credit ratings",
  what: "countries",
  provider: "wikipedia",
  live: false,
  everyMs: 21_600_000,
  key: { default: "*", label: "Country", placeholder: "All, or a country name" },
  params: [
    { name: "q", label: "Search", default: "", placeholder: "Country words" },
    { name: "grade", label: "Grade", default: "", options: opts(["", "All"], ["IG", "Investment grade"], ["HY", "High yield"]) },
  ],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [
          {
            id: "ratings",
            label: "Ratings",
            table: "ratings",
            columns: [
              c("country", "Country", "text", { width: "minmax(140px, 2fr)" }),
              c("sp", "S&P", "text"),
              c("sp_outlook", "Outlook", "text"),
              c("fitch", "Fitch", "text"),
              c("fitch_outlook", "Outlook", "text"),
              c("moodys", "Moody's", "text"),
              c("moodys_outlook", "Outlook", "text"),
              c("avg_notch", "Avg notch", "num", { dp: 1 }),
              c("split", "Split", "int"),
              c("sp_date", "S&P date", "text"),
            ],
          },
        ]
      : [{ id: "agencies", label: "Agencies", table: "agencies", columns: [c("agency", "Agency", "text"), c("rating", "Rating", "text"), c("notch", "Notch", "int"), c("outlook", "Outlook", "text"), c("date", "Date", "text"), c("reference", "Reference", "text")] }],
  notes: [
    { key: "country", label: "Country" },
    { key: "avg_notch", label: "Avg notch" },
    { key: "grade", label: "Grade" },
    { key: "countries", label: "Countries" },
    { key: "notch_scale", label: "Scale" },
    { key: "license", label: "License" },
  ],
  detail: (_a, rows) => `${rows.length} rows · Wikipedia's list of countries by credit rating (CC BY-SA 4.0) · ratings dated after the cutoff are withheld · activate a row for one country`,
  drill: drillText("country"),
};

// -------------------------------------------------------------------------------------------------- TERMP

export const TERMP: BoardSpec = {
  board: "termp",
  className: "brd-termp",
  label: "Term premium and real rates",
  what: "term premia",
  provider: "fred_alfred",
  live: false,
  everyMs: 3_600_000,
  key: { default: "US", label: "Market", options: opts(["US", "US (Kim-Wright)"], ["BR", "Brazil (B3 swaps)"]) },
  params: [{ name: "years", label: "Window", default: "5", options: opts(["1", "1 year"], ["2", "2 years"], ["5", "5 years"], ["10", "10 years"]) }],
  views: (key): readonly ViewDef[] =>
    key.toUpperCase() === "BR"
      ? [{ id: "curve", label: "Real rates", table: "curve", columns: [c("tenor", "Tenor", "text"), c("pre", "Pré %", "num", { dp: 3 }), c("real", "Real %", "num", { dp: 3 }), c("breakeven", "Breakeven %", "num", { dp: 3 }), c("slope_vs_1y_bp", "vs 1Y (bp)", "signed", { dp: 0, tone: true })] }]
      : [
          { id: "premia", label: "Premia", table: "premia", columns: [c("tenor", "Tenor", "text"), c("date", "Date", "text"), c("premium", "Premium %", "num", { dp: 3 }), c("chg_1m", "1M", "signed", { dp: 3, tone: true }), c("chg_1y", "1Y", "signed", { dp: 3, tone: true }), c("pctl", "Pctl", "num", { dp: 0 }), c("z", "z", "signed", { dp: 2 })] },
          { id: "history", label: "History", table: "history", columns: [c("date", "Date", "text"), c("tp10", "TP 10Y", "num", { dp: 3 }), c("tp2", "TP 2Y", "num", { dp: 3 }), c("fitted10", "Fitted 10Y", "num", { dp: 3 }), c("expected10", "Expected 10Y", "num", { dp: 3 })], chart: { y: "tp10", label: "10Y term premium %" } },
        ],
  notes: [
    { key: "fitted_10y", label: "Fitted 10Y %" },
    { key: "expected_10y", label: "Expected path 10Y %" },
    { key: "real_1y", label: "Real 1Y %" },
    { key: "session", label: "Session" },
    { key: "model", label: "Model" },
    { key: "not_shown", label: "Not shown" },
  ],
  detail: (a, rows) =>
    a.source === "b3_swap"
      ? `${rows.length} tenors · B3 swaps (official): DI × pré and DI × IPCA`
      : `${rows.length} rows · Kim-Wright model (Federal Reserve Board) via FRED (your key) · expected = fitted − premium`,
};

// -------------------------------------------------------------------------------------------------- TRACE

export const TRACE: BoardSpec = {
  board: "trace",
  className: "brd-trace",
  label: "Bond market volumes",
  what: "categories",
  provider: "finra_trace",
  live: false,
  everyMs: 21_600_000,
  key: { default: "*", label: "Month", placeholder: "Latest, or YYYY-MM" },
  params: [],
  views: () => [
    {
      id: "activity",
      label: "Activity",
      table: "activity",
      columns: [
        c("category", "Category", "text", { width: "minmax(160px, 2fr)" }),
        c("trades_total", "Trades", "compact"),
        c("trades_mom_pct", "Trades MoM %", "signedPct", { dp: 1, tone: true }),
        c("par_mn_total", "Par ($ mn)", "compact"),
        c("par_mn_mom_pct", "Par MoM %", "signedPct", { dp: 1, tone: true }),
        c("avg_trades_total", "Avg daily trades", "compact"),
        c("avg_par_mn_total", "Avg daily par ($ mn)", "compact"),
        c("trades_customer", "Customer trades", "compact"),
        c("trades_interdealer", "Interdealer trades", "compact"),
        c("trades_ats", "ATS trades", "compact"),
      ],
    },
  ],
  notes: [
    { key: "month", label: "Month" },
    { key: "parts", label: "Parts" },
    { key: "not_shown", label: "Not shown" },
  ],
  detail: (_a, rows) => `${rows.length} categories · FINRA TRACE public monthly volume report · MoM vs the month before`,
};
