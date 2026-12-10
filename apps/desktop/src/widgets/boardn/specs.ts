// The batch N boards (PersonalBB parity): SETOR, MNA, RATG, BANKS, GOVC, CO2 and ATTN. The host computes every value
// (`market.board`, S4); these specs only name and format what it returns. Security-scoped codes take the panel's
// security as their key (B3 tickers without the `.SA` venue).
import type { WidgetMountContext } from "../../registry/contracts";
import { hostSymbol } from "../derivs/shared";
import type { BoardRow } from "../board/data";
import type { BoardSpec, Choice, ColDef, ViewDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));

/** The panel's security as a plain ticker (`PETR4 B3` → `PETR4`), or null. */
export function tickerOf(ctx: WidgetMountContext): string | null {
  const s = hostSymbol(ctx.symbolDisplay);
  return s === null ? null : s.endsWith(".SA") ? s.slice(0, -3) : s;
}

const drillTicker = (row: BoardRow): string | null => (typeof row["ticker"] === "string" ? row["ticker"] : null);

// ------------------------------------------------------------------------------------------------ SETOR

const SETOR_MEMBERS: ColDef[] = [
  c("rank", "#", "int", { width: "minmax(36px, 0.4fr)" }),
  c("ticker", "Ticker", "text", { width: "minmax(64px, 0.7fr)" }),
  c("name", "Name", "text", { width: "minmax(140px, 2fr)" }),
  c("subsector", "Subsector", "text"),
  c("highlight", "★", "text", { width: "minmax(28px, 0.3fr)" }),
  c("weight", "Weight %", "num", { dp: 3 }),
  c("market_cap", "Mkt cap (bn)", "num", { dp: 1 }),
  c("pe", "P/E", "num", { dp: 1 }),
  c("ev_ebitda", "EV/EBITDA", "num", { dp: 1 }),
  c("pvp", "P/VP", "num", { dp: 2 }),
  c("dy", "DY %", "num", { dp: 1 }),
  c("roe", "ROE %", "num", { dp: 1 }),
  c("net_margin", "Net margin %", "num", { dp: 1 }),
  c("net_debt_ebitda", "ND/EBITDA", "num", { dp: 1 }),
  c("score", "Score", "num", { dp: 0 }),
  c("pvp_residual", "P/VP vs fit", "signed", { dp: 2, tone: true }),
];

export const SETOR: BoardSpec = {
  board: "setor",
  className: "brd-setor",
  label: "Sector panel",
  what: "sector members",
  provider: "brapi",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Sector or ticker", placeholder: "Sector (financials, utilities…) or IBrA ticker", fromCtx: tickerOf },
  params: [],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [{ id: "sectors", label: "Sectors", table: "sectors", columns: [c("id", "ID", "text"), c("sector", "Setor", "text"), c("sector_en", "Sector", "text"), c("count", "Companies", "int")] }]
      : [
          { id: "members", label: "Members", table: "members", columns: SETOR_MEMBERS, chart: { y: "score", label: "Score (0–100)" } },
          {
            id: "boxes",
            label: "Distribution",
            table: "boxes",
            columns: [
              c("label", "Multiple", "text"),
              c("better", "Better", "text"),
              c("n", "N", "int"),
              c("min", "Min"),
              c("q1", "Q1"),
              c("median", "Median"),
              c("q3", "Q3"),
              c("max", "Max"),
              c("mean", "Mean"),
            ],
          },
        ],
  notes: [
    { key: "sector", label: "Setor" },
    { key: "sector_en", label: "Sector" },
    { key: "highlight", label: "Ticker" },
    { key: "members", label: "IBrA companies" },
    { key: "fit_slope", label: "P/VP per ROE pt" },
    { key: "fit_intercept", label: "Fit intercept" },
    { key: "fit_r2", label: "Fit R²" },
    { key: "missing", label: "No multiples" },
    { key: "why", label: "Note" },
  ],
  detail: (a, rows) =>
    a.table === "sectors"
      ? `${rows.length} B3 sectors of the IBrA (one class per company) · activate a row to open it`
      : `${rows.length} companies · IBrA members (B3) · multiples: brapi Pro (provided, else computed; non-positive valuation multiples omitted) · score = mean oriented percentile over ≥ 3 multiples · fit P/VP = a + b·ROE`,
  drill: (row) => (typeof row["id"] === "string" ? row["id"] : null),
};

// -------------------------------------------------------------------------------------------------- MNA

export const MNA: BoardSpec = {
  board: "mna",
  className: "brd-mna",
  label: "M&A deal scanner",
  what: "deals",
  provider: "sec_efts",
  live: false,
  everyMs: 1_800_000,
  key: { default: "*", label: "Company", placeholder: "All deals, or a ticker" },
  params: [
    { name: "market", label: "Market", default: "ALL", options: opts(["ALL", "US + Brazil"], ["US", "US (SEC)"], ["BR", "Brazil (CVM)"]) },
    { name: "days", label: "Window", default: "30", options: opts(["7", "7 days"], ["30", "30 days"], ["90", "90 days"], ["365", "1 year"]) },
    { name: "confidence", label: "Confidence", default: "MEDIUM", options: opts(["HIGH", "High"], ["MEDIUM", "Medium +"], ["LOW", "All"]) },
  ],
  views: () => [
    {
      id: "deals",
      label: "Deals",
      table: "deals",
      columns: [
        c("date", "Last", "text"),
        c("target", "Target", "text", { width: "minmax(140px, 2fr)" }),
        c("acquirer", "Acquirer", "text", { width: "minmax(120px, 1.6fr)" }),
        c("type", "Type", "text"),
        c("market", "Mkt", "text"),
        c("status", "Status", "text"),
        c("conf", "Conf.", "text"),
        c("docs", "Docs", "int"),
        c("first", "First", "text"),
        c("subject", "Subject", "text", { width: "minmax(180px, 3fr)" }),
        c("link", "Link", "text"),
      ],
    },
    { id: "filings", label: "Filings", table: "filings" },
  ],
  notes: [
    { key: "scan", label: "Scan" },
    { key: "window", label: "Window" },
    { key: "deals", label: "Deals" },
    { key: "ticker", label: "Company" },
  ],
  detail: (_a, rows) => `${rows.length} deals · SEC EDGAR full-text search (your declared User-Agent) and CVM IPE filings, grouped by company and deal family · keyword rules, not legal advice`,
};

// ------------------------------------------------------------------------------------------------- RATG

export const RATG: BoardSpec = {
  board: "ratg",
  className: "brd-ratg",
  label: "Company credit ratings",
  what: "rating filings",
  provider: "cvm_ipe",
  live: false,
  everyMs: 21_600_000,
  key: { default: "PETR4", label: "Company", placeholder: "B3 ticker (PETR4, VALE3…)", fromCtx: tickerOf },
  params: [
    { name: "years", label: "Years", default: "3", options: opts(["1", "1 year"], ["3", "3 years"], ["6", "6 years"]) },
    { name: "only", label: "Filings", default: "", options: opts(["", "Reports and mentions"], ["REPORTS", "Agency reports only"]) },
  ],
  views: () => [
    {
      id: "reports",
      label: "Filings",
      table: "reports",
      columns: [
        c("filed", "Filed", "text"),
        c("agency", "Agency", "text"),
        c("grade", "Grade", "text"),
        c("subject", "Subject", "text", { width: "minmax(200px, 3fr)" }),
        c("period", "Reference", "text"),
        c("type", "Type", "text"),
        c("match", "Match", "text"),
        c("link", "Link", "text"),
      ],
    },
  ],
  notes: [
    { key: "name", label: "Issuer" },
    { key: "cvm_code", label: "CVM code" },
    { key: "reports", label: "Filings" },
    { key: "agencies", label: "Agencies (latest)" },
    { key: "grade", label: "Grade" },
  ],
  detail: (_a, rows) => `${rows.length} filings · CVM IPE (official): agency reports by type, mentions by subject · the grade is in the document, never inferred`,
};

// ------------------------------------------------------------------------------------------------ BANKS

const BANK_COLS: ColDef[] = [
  c("ticker", "Ticker", "text", { width: "minmax(64px, 0.7fr)" }),
  c("name", "Bank", "text"),
  c("period", "Quarter", "text"),
  c("assets", "Assets (bn)", "num", { dp: 1 }),
  c("credit", "Credit (bn)", "num", { dp: 1 }),
  c("equity", "Equity (bn)", "num", { dp: 1 }),
  c("income", "Net income (bn)", "num", { dp: 2 }),
  c("roe", "ROE % (TTM)", "num", { dp: 1 }),
  c("basel", "Basel %", "num", { dp: 1 }),
  c("cet1", "CET1 %", "num", { dp: 1 }),
  c("tier1", "Tier 1 %", "num", { dp: 1 }),
  c("npl_proxy", "NPL proxy %", "num", { dp: 2 }),
  c("problem_pct", "Problem assets %", "num", { dp: 2 }),
];

export const BANKS: BoardSpec = {
  board: "banks",
  className: "brd-banks",
  label: "Brazilian banks",
  what: "bank figures",
  provider: "bcb_ifdata",
  live: false,
  everyMs: 21_600_000,
  key: {
    default: "*",
    label: "Bank",
    options: opts(["*", "All banks"], "ITUB4", "BBDC4", "BBAS3", "SANB11", "BPAC11", "BRSR6", "ABCB4", "BMGB4", "ROXO34"),
  },
  params: [{ name: "period", label: "Quarter", default: "", placeholder: "Latest, or YYYYMM (202509)" }],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [{ id: "banks", label: "Banks", table: "banks", columns: BANK_COLS }]
      : [
          { id: "banks", label: "Quarters", table: "banks", columns: BANK_COLS, chart: { y: "roe", label: "ROE % (TTM)" } },
          { id: "risk", label: "Credit risk", table: "risk", columns: [c("period", "Quarter", "text"), c("bucket", "Bucket", "text"), c("amount", "Amount (bn)", "num", { dp: 2 }), c("share", "Share %", "num", { dp: 2 })] },
        ],
  notes: [
    { key: "period", label: "Quarter" },
    { key: "name", label: "Bank" },
    { key: "bcb_code", label: "BCB code" },
    { key: "basis", label: "NPL basis" },
    { key: "periods", label: "Quarters published" },
    { key: "why", label: "Note" },
  ],
  detail: (_a, rows) => `${rows.length} rows · BCB IF.data (official, quarterly) · BRL billions · ROE: trailing twelve months over average equity`,
  drill: drillTicker,
};

// ------------------------------------------------------------------------------------------------- GOVC

export const GOVC: BoardSpec = {
  board: "govc",
  className: "brd-govc",
  label: "Government contracts",
  what: "public contracts",
  provider: "pncp",
  live: false,
  everyMs: 21_600_000,
  key: { default: "PETR4", label: "Supplier", placeholder: "B3 ticker or CNPJ", fromCtx: tickerOf },
  params: [],
  views: () => [
    {
      id: "contracts",
      label: "Contracts",
      table: "contracts",
      columns: [
        c("signed", "Signed", "text"),
        c("agency", "Agency", "text", { width: "minmax(160px, 2fr)" }),
        c("sphere", "Sphere", "text"),
        c("uf", "UF", "text", { width: "minmax(36px, 0.4fr)" }),
        c("object", "Object", "text", { width: "minmax(200px, 3fr)" }),
        c("value", "Value", "compact"),
        c("ends", "Ends", "text"),
        c("status", "Status", "text"),
        c("modality", "Modality", "text"),
        c("url", "Link", "text"),
      ],
    },
    { id: "breakdown", label: "Breakdown", table: "breakdown", columns: [c("by", "By", "text"), c("name", "Name", "text", { width: "minmax(160px, 2fr)" }), c("contracts", "Contracts", "int"), c("value", "Value", "compact")] },
  ],
  notes: [
    { key: "name", label: "Supplier" },
    { key: "cnpj", label: "CNPJ" },
    { key: "contracts", label: "Contracts" },
    { key: "in_force", label: "In force" },
    { key: "in_force_bn", label: "In force (BRL bn)" },
    { key: "signed_12m", label: "Signed 12 m" },
    { key: "signed_12m_bn", label: "Signed 12 m (BRL bn)" },
    { key: "truncated", label: "Truncated" },
  ],
  detail: (_a, rows) => `${rows.length} rows · PNCP (official): contracts whose supplier shares the company's CNPJ root · values as published`,
};

// -------------------------------------------------------------------------------------------------- CO2

export const CO2: BoardSpec = {
  board: "co2",
  className: "brd-co2",
  label: "Emissions by asset",
  what: "emitting assets",
  provider: "climate_trace",
  live: false,
  everyMs: 86_400_000,
  key: { default: "PETR4", label: "Company", placeholder: "B3 ticker, or * for a country", fromCtx: tickerOf },
  params: [
    { name: "owner", label: "Owner ID", default: "", placeholder: "Climate TRACE owner (E…)" },
    { name: "search", label: "Search owners", default: "", placeholder: "Name (candidates only)" },
    { name: "country", label: "Country", default: "BRA", placeholder: "ISO-3 (BRA, USA…)" },
  ],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [{ id: "sectors", label: "Sectors", table: "sectors", columns: [c("sector", "Sector", "text"), c("co2e_t", "t CO2e", "compact"), c("assets", "Assets", "int")] }]
      : [
          {
            id: "assets",
            label: "Assets",
            table: "assets",
            columns: [
              c("asset", "Asset", "text", { width: "minmax(160px, 2fr)" }),
              c("sector", "Sector", "text"),
              c("type", "Type", "text"),
              c("country", "Country", "text"),
              c("co2e_t", "t CO2e", "compact"),
              c("year", "Year", "int"),
              c("co_owners", "Co-owners", "text"),
            ],
          },
          { id: "breakdown", label: "Breakdown", table: "breakdown", columns: [c("by", "By", "text"), c("name", "Name", "text"), c("co2e_t", "t CO2e", "compact"), c("share", "Share %", "num", { dp: 1 })] },
          { id: "links", label: "Owner links", table: "links", columns: [c("owner_id", "Owner", "text"), c("name", "Name", "text"), c("confidence", "Link", "text")] },
          { id: "candidates", label: "Candidates", table: "candidates", columns: [c("owner_id", "Owner", "text"), c("name", "Name", "text")] },
        ],
  notes: [
    { key: "total_mt", label: "Total (Mt CO2e)" },
    { key: "assets_found", label: "Assets" },
    { key: "assets_read", label: "Read" },
    { key: "country", label: "Country" },
    { key: "year", label: "Year" },
    { key: "co2e_mt", label: "Mt CO2e" },
    { key: "rank", label: "World rank" },
    { key: "change_mt", label: "Change (Mt)" },
    { key: "reviewed", label: "Links reviewed" },
    { key: "licence", label: "Licence" },
    { key: "why", label: "Note" },
  ],
  detail: (a, rows) =>
    a.table === "sectors"
      ? `${rows.length} sectors · Climate TRACE country totals (CC BY 4.0)`
      : `${rows.length} rows · Climate TRACE estimates (CC BY 4.0), gross per asset, latest year each record carries · owners linked by a reviewed table or an explicit ID, never by name`,
};

// ------------------------------------------------------------------------------------------------- ATTN

export const ATTN: BoardSpec = {
  board: "attn",
  className: "brd-attn",
  label: "Public attention",
  what: "page views",
  provider: "wikimedia",
  live: false,
  everyMs: 21_600_000,
  key: { default: "*", label: "Company", placeholder: "Ticker, or * for the basket", fromCtx: tickerOf },
  params: [
    { name: "project", label: "Wikipedia", default: "EN", options: opts(["EN", "English"], ["PT", "Português"]) },
    { name: "days", label: "History", default: "90", options: opts(["30", "30 days"], ["90", "90 days"], ["180", "180 days"], ["365", "1 year"]) },
    { name: "article", label: "Article", default: "", placeholder: "Article title (overrides the map)" },
  ],
  views: (key): readonly ViewDef[] =>
    key === "*"
      ? [
          {
            id: "rank",
            label: "Basket",
            table: "rank",
            columns: [
              c("ticker", "Ticker", "text"),
              c("article", "Article", "text", { width: "minmax(140px, 2fr)" }),
              c("last_views", "Last", "int"),
              c("avg_7d", "7d avg", "num", { dp: 0 }),
              c("avg_30d", "30d avg", "num", { dp: 0 }),
              c("z_7d", "z (7d)", "signed", { dp: 2, tone: true }),
              c("ratio_7d", "×base", "num", { dp: 2 }),
              c("peak_date", "Peak", "text"),
              c("spike", "Spike", "text"),
              c("error", "Error", "text"),
            ],
          },
        ]
      : [{ id: "views", label: "Daily views", table: "views", columns: [c("day", "Day", "text"), c("views", "Views", "int"), c("ma7", "7d avg", "num", { dp: 0 }), c("ma30", "30d avg", "num", { dp: 0 })], chart: { y: "views", label: "Daily views" } }],
  notes: [
    { key: "article", label: "Article" },
    { key: "mapping", label: "Mapping" },
    { key: "last_views", label: "Yesterday" },
    { key: "avg_7d", label: "7d avg" },
    { key: "avg_30d", label: "30d avg" },
    { key: "z_7d", label: "z (7d)" },
    { key: "ratio_7d", label: "×base" },
    { key: "peak", label: "Peak" },
    { key: "spike", label: "Spike" },
    { key: "why", label: "Note" },
  ],
  detail: (a, rows) =>
    a.table === "rank"
      ? `${rows.length} names ranked by 7-day z-score · Wikimedia pageviews (human, all access) · activate a row for its history`
      : `${rows.length} days · Wikimedia pageviews (human, all access) · spike: z ≥ 2 and ≥ 1.5× the baseline`,
  drill: drillTicker,
};

export const BOARD_N_SPECS: readonly BoardSpec[] = [SETOR, MNA, RATG, BANKS, GOVC, CO2, ATTN];
