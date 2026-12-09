// Mock 85-command catalog. Mirrors crates/sentinel-core/src/commands.rs
// (codes, aliases, domains, scopes, asset-class applicability); parity is
// enforced by src/__tests__/catalog-parity.test.ts.

export const ASSET_CLASSES = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT", "PM", "MAC"] as const;
export type AssetClass = (typeof ASSET_CLASSES)[number];

export const DOMAINS = [
  "Core & Navigation",
  "Equities & Fundamentals",
  "Charting & Quant Stats",
  "Market Surveillance & Macro",
  "Derivatives, FX & Crypto/Perps",
  "News, Events & Predictions",
  "SQuant & AI Cockpit",
] as const;
export type DomainName = (typeof DOMAINS)[number];

export type CommandScope = "global" | "security" | "either";

export interface CommandSpec {
  code: string;
  aliases: readonly string[];
  domain: DomainName;
  domainIndex: number;
  scope: CommandScope;
  /** Empty = not asset-class scoped (global commands). */
  assetClasses: readonly AssetClass[];
  title: string;
  /** Semantic search keywords (e.g. fomc -> MECO). */
  keywords: readonly string[];
}

const NONE: readonly AssetClass[] = [];
const ANY: readonly AssetClass[] = ASSET_CLASSES;
const PRICED: readonly AssetClass[] = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"];
const EQ_ONLY: readonly AssetClass[] = ["EQ"];
const EQ_ETF: readonly AssetClass[] = ["EQ", "ETF"];
const OPT_LIKE: readonly AssetClass[] = ["OPT", "EQ", "ETF", "IDX", "FUT"];
const CURVE: readonly AssetClass[] = ["BND", "CUR", "CMD", "FUT", "IDX"];
const COT_SET: readonly AssetClass[] = ["CMD", "FUT", "CUR"];
const CUR_ONLY: readonly AssetClass[] = ["CUR"];
const COMMODITY: readonly AssetClass[] = ["CMD", "FUT"];
const CRYPTO: readonly AssetClass[] = ["PERP", "CC"];

type Row = readonly [
  code: string,
  aliases: readonly string[],
  scope: CommandScope,
  classes: readonly AssetClass[],
  title: string,
  keywords: string,
];

// Rows are grouped by domain in canonical order: 12 + 18 + 11 + 15 + 11 + 10 + 8 = 85.
const ROWS: readonly (readonly Row[])[] = [
  [
    ["CMD", [], "global", NONE, "Command catalog", "commands list palette search"],
    ["WS", [], "global", NONE, "Workspaces", "layout tiling presets saved profile"],
    ["HELP", [], "global", NONE, "Help", "docs manual shortcuts f1"],
    ["SET", [], "global", NONE, "Settings", "preferences options theme config"],
    ["KEYS", [], "global", NONE, "API keys vault", "vault byok credentials secrets provider"],
    ["CONNECT", [], "global", NONE, "Connections", "providers status link feeds"],
    ["ENT", [], "global", NONE, "Entitlements", "permissions licenses access"],
    ["SECF", [], "global", NONE, "Security finder", "search symbol lookup ticker"],
    ["AL", [], "global", NONE, "Alerts", "alert notify trigger price"],
    ["NOTE", [], "global", NONE, "Notes", "notepad memo annotations"],
    ["CALC", [], "global", NONE, "Calculator", "math compute"],
    ["CHANGE", [], "global", NONE, "Change log", "release updates whats new"],
  ],
  [
    ["DES", [], "security", PRICED, "Security description", "description overview profile snapshot"],
    ["FA", [], "security", EQ_ONLY, "Financial analysis", "fundamentals statements income balance"],
    ["EQS", [], "global", NONE, "Equity screener", "screen filter scan"],
    ["ERN", [], "security", EQ_ONLY, "Earnings", "earnings results quarterly eps"],
    ["EM", [], "security", EQ_ONLY, "Earnings model", "estimates model forecast"],
    ["EE", [], "security", EQ_ONLY, "Earnings estimates", "consensus estimates eps"],
    ["EEG", [], "security", EQ_ONLY, "Earnings estimate graph", "estimates revisions chart"],
    ["CF", [], "security", EQ_ONLY, "Company filings", "filings sec 10-k 10-q documents"],
    ["HDS", ["OWN"], "security", EQ_ETF, "Holders", "ownership shareholders institutional"],
    ["ANR", [], "security", EQ_ONLY, "Analyst recommendations", "analysts ratings target price"],
    ["DVD", ["DIV"], "security", EQ_ETF, "Dividends", "dividend yield payout ex-date"],
    ["SI", [], "security", EQ_ETF, "Short interest", "short squeeze borrow"],
    ["SPLC", [], "security", EQ_ONLY, "Supply chain", "suppliers customers graph relationships"],
    ["EVT", [], "security", EQ_ONLY, "Corporate events", "events calendar splits spinoff"],
    ["GICS", [], "global", NONE, "Sector classification", "gics sectors industry taxonomy"],
    ["RA", [], "security", EQ_ONLY, "Research analytics", "research reports ratios"],
    ["STAT", [], "security", PRICED, "Statistics", "stats summary volatility"],
    ["KPI", [], "security", EQ_ONLY, "Company KPIs", "metrics operating indicators"],
  ],
  [
    ["G", [], "security", ANY, "Price graph", "chart candle line price"],
    ["GIP", ["GIP5"], "security", PRICED, "Intraday graph", "intraday minute chart"],
    ["GN", [], "security", PRICED, "Graph with news", "chart news overlay"],
    ["HMS", [], "security", PRICED, "Historical multi-security", "compare overlay relative performance"],
    ["HP", [], "security", ANY, "Historical prices", "history ohlcv table"],
    ["BETA", [], "security", PRICED, "Beta analysis", "regression benchmark risk"],
    ["HRH", [], "security", PRICED, "Return histogram", "histogram distribution returns"],
    ["GV", [], "security", ANY, "Volatility graph", "vol realized implied"],
    ["GR", [], "security", ANY, "Ratio graph", "spread ratio relative"],
    ["GG", [], "security", ANY, "Composite graphs", "multi-chart grid"],
    ["GRID", [], "global", NONE, "Chart grid", "grid mini charts small multiples universe"],
  ],
  [
    ["QM", [], "either", PRICED, "Quote monitor", "quotes watchlist monitor streaming"],
    ["WL", [], "global", NONE, "Watchlists", "lists portfolio monitor favorites"],
    ["FOCUS", [], "global", NONE, "Focus view", "dashboard overview"],
    ["MOST", ["MOV"], "global", NONE, "Most active movers", "movers gainers losers active"],
    ["IMAP", ["HMAP"], "global", NONE, "Market heatmap", "heatmap treemap sectors"],
    ["WEI", [], "global", NONE, "World equity indices", "indices world markets"],
    ["WEIF", [], "global", NONE, "World index futures", "futures indices premarket"],
    ["MKT", [], "global", NONE, "Market summary", "markets overview snapshot"],
    ["GC", [], "security", CURVE, "Curves", "yield curve term structure"],
    ["WIRP", [], "global", NONE, "World interest rate probabilities", "rates probabilities central bank fed ecb"],
    ["GTM", [], "global", NONE, "Global trade monitor", "trade flows tariffs"],
    ["MECO", ["ECO"], "global", NONE, "Macro economics", "fomc macro economy gdp cpi inflation employment"],
    ["CENB", [], "global", NONE, "Central banks", "central bank copom selic ecb fed policy rate decisions"],
    ["COT", [], "security", COT_SET, "Commitments of traders", "positioning cftc futures"],
    ["MAP", [], "global", NONE, "Geo map", "globe geography world"],
  ],
  [
    ["OMON", ["VOMON"], "security", OPT_LIKE, "Option monitor", "options chain monitor volatility"],
    ["OVD", [], "security", OPT_LIKE, "Option volatility surface", "vol surface skew smile 3d"],
    ["OVME", [], "security", OPT_LIKE, "Option valuation", "options pricer greeks"],
    ["DOM", [], "security", PRICED, "Depth of market", "orderbook level2 depth"],
    ["TAS", [], "security", PRICED, "Time and sales", "tape trades prints"],
    ["FX", ["FXIP", "FXG"], "either", CUR_ONLY, "Foreign exchange", "currency forex rates"],
    ["GLCO", ["CO"], "either", COMMODITY, "Global commodities", "commodities oil gold energy metals"],
    ["FG", [], "global", NONE, "Fear and greed", "sentiment index crypto"],
    ["HYPE", ["PERP"], "security", CRYPTO, "Perpetuals", "perps funding crypto hyperliquid"],
    ["CRYP", [], "global", NONE, "Crypto monitor", "crypto bitcoin coins btc eth binance"],
    ["ALLQ", [], "security", PRICED, "All quotes", "venues composite quotes"],
  ],
  [
    ["N", [], "either", ANY, "News", "headlines stories wire"],
    ["TOP", [], "global", NONE, "Top news", "top headlines"],
    ["TREND", [], "either", ANY, "Trending", "trending buzz popular"],
    ["ECAL", [], "global", NONE, "Economic calendar", "calendar releases schedule"],
    ["TRAN", ["CALL"], "security", EQ_ONLY, "Transcripts", "earnings call transcript"],
    ["IPO", [], "global", NONE, "IPO monitor", "listings offerings"],
    ["HALT", [], "global", NONE, "Trading halts", "halts circuit breaker suspended"],
    ["POLY", [], "global", NONE, "Polymarket", "prediction markets odds"],
    ["KALSHI", [], "global", NONE, "Kalshi", "prediction markets event contracts"],
    ["GEO", [], "global", NONE, "Geopolitical events", "geopolitics risk conflict"],
  ],
  [
    ["QNT", [], "global", NONE, "SQuant Studio", "jupyter notebook marimo python quant squant query backtest"],
    ["WIDGETS", [], "global", NONE, "SQuant apps", "dot commands custom"],
    ["NASK", [], "global", NONE, "AI copilot", "ai assistant ask chat llm"],
    ["MATRIX", [], "global", NONE, "Batch extraction matrix", "extraction documents batch kpi"],
    ["KPI_EXT", [], "security", EQ_ONLY, "Extracted KPIs", "docling ocr provenance citations"],
    ["MCP", [], "global", NONE, "MCP servers", "model context protocol tools agents"],
    ["PORT", ["PRTU"], "global", NONE, "Portfolio", "positions pnl holdings"],
    ["JRNL", [], "global", NONE, "Research journal", "journal thesis log"],
  ],
];

export const COMMANDS: readonly CommandSpec[] = ROWS.flatMap((rows, domainIndex) =>
  rows.map(([code, aliases, scope, assetClasses, title, keywords]): CommandSpec => ({
    code,
    aliases,
    domain: DOMAINS[domainIndex] as DomainName,
    domainIndex,
    scope,
    assetClasses,
    title,
    keywords: keywords.split(" "),
  })),
);

export const COMMAND_COUNT = 85;

const BY_NAME = new Map<string, CommandSpec>();
for (const cmd of COMMANDS) {
  BY_NAME.set(cmd.code, cmd);
  for (const alias of cmd.aliases) {
    BY_NAME.set(alias, cmd);
  }
}

/** ASCII-only upper-casing (Rust `to_ascii_uppercase` parity; no Unicode case folding). */
export function asciiUpper(text: string): string {
  return text.replace(/[a-z]/g, (c) => c.toUpperCase());
}

/** Resolves a canonical code or alias (ASCII case-insensitive). */
export function resolveCommand(codeOrAlias: string): CommandSpec | undefined {
  return BY_NAME.get(asciiUpper(codeOrAlias));
}

export function commandsInDomain(domainIndex: number): readonly CommandSpec[] {
  return COMMANDS.filter((c) => c.domainIndex === domainIndex);
}

export function toAssetClass(token: string): AssetClass | undefined {
  const up = asciiUpper(token);
  return (ASSET_CLASSES as readonly string[]).includes(up) ? (up as AssetClass) : undefined;
}
