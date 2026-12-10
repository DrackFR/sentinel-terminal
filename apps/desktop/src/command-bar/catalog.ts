// Mock 219-command catalog. Mirrors crates/sentinel-core/src/commands.rs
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
  /** One-line description (set on the PersonalBB-parity codes, SPEC-0011 A9). */
  description?: string;
}

const NONE: readonly AssetClass[] = [];
const ANY: readonly AssetClass[] = ASSET_CLASSES;
const PRICED: readonly AssetClass[] = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"];
const EQ_ONLY: readonly AssetClass[] = ["EQ"];
const EQ_ETF: readonly AssetClass[] = ["EQ", "ETF"];
const EQ_ETF_FUT: readonly AssetClass[] = ["EQ", "ETF", "FUT"];
const OPOS_CLASSES: readonly AssetClass[] = ["EQ", "ETF", "IDX", "CC"];
const OPT_LIKE: readonly AssetClass[] = ["OPT", "EQ", "ETF", "IDX", "FUT"];
const CURVE: readonly AssetClass[] = ["BND", "CUR", "CMD", "FUT", "IDX"];
const COT_SET: readonly AssetClass[] = ["CMD", "FUT", "CUR"];
const CUR_ONLY: readonly AssetClass[] = ["CUR"];
const COMMODITY: readonly AssetClass[] = ["CMD", "FUT"];
const CRYPTO: readonly AssetClass[] = ["PERP", "CC"];
const INDEX: readonly AssetClass[] = ["IDX", "ETF"];
const BND_ONLY: readonly AssetClass[] = ["BND"];

type Row = readonly [
  code: string,
  aliases: readonly string[],
  scope: CommandScope,
  classes: readonly AssetClass[],
  title: string,
  keywords: string,
  description?: string,
];

// Rows are grouped by domain in canonical order: 23 + 44 + 34 + 50 + 29 + 20 + 19 = 219.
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
    ["FAV", [], "global", NONE, "Favorite commands", "favorites speed keys shortcuts pinned", "Pinned favorite commands run by click, number or Ctrl+Shift+1..9."],
    ["RTN", [], "global", NONE, "Command routines", "routines macro sequence batch run history", "Saved sequences of commands run in order, with a run history."],
    ["SNAP", [], "global", NONE, "Reproducible snapshots", "snapshot reproducible provenance capture panel", "Frozen copies of what a panel showed: function, parameters, rows, source and capture time."],
    ["CLOCK", [], "global", NONE, "World clock", "clock time zones cities weather local", "World clock with local time and the day's weather in each chosen city."],
    ["IMPORT", [], "global", NONE, "Manual file import", "import cotahist b3 file zip upload", "Imports a manually downloaded B3 COTAHIST daily price file into local storage."],
    ["XL", [], "global", NONE, "Spreadsheet formulas", "excel spreadsheet formulas export bdp bdh", "Builds spreadsheet formulas that pull terminal values, history and tables into Excel."],
    ["FLDS", [], "global", NONE, "Field catalogue", "fields dictionary data catalogue units source", "Data dictionary of every displayed field with description, unit, frequency and source."],
    ["HOME", [], "global", NONE, "Start of day", "home start day attention agenda morning", "Start-of-day screen: items needing attention, the day's agenda and market overview."],
    ["TV", [], "global", NONE, "Live TV", "tv video stream channels live", "Live video channels the user adds by name and link, shown inside the workspace."],
    ["IB", [], "global", NONE, "Chat rooms", "chat messaging rooms blast im", "Chat rooms and folders with broadcast messages and a message history."],
    ["MT5", [], "global", NONE, "MetaTrader 5 link", "metatrader mt5 broker realtime b3 terminal", "Read-only real-time B3 feed from the user's local MetaTrader 5 terminal."],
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
    ["SEGM", [], "security", EQ_ONLY, "Revenue segments", "segments revenue sources breakdown business", "Revenue by business segment as the company reports it, with year-over-year growth."],
    ["OWNN", [], "security", EQ_ONLY, "Ownership network", "ownership network stakes subsidiaries parents graph", "Who owns the company and what it owns, walked several steps up and down."],
    ["COMP", [], "either", EQ_ONLY, "Comparable companies", "comparables peers comps multiples relative", "Peer companies with valuation multiples, margins and returns side by side."],
    ["FDMT", [], "either", EQ_ONLY, "Fundamentals table", "fundamentals ratios pe roe margins table", "Fundamentals of typed tickers or the portfolio: multiples, yield, returns, margins, debt."],
    ["MGMT", [], "security", EQ_ONLY, "Company management", "management board directors executives officers", "Executives, board and committees with role, election date and pay."],
    ["FH", [], "security", EQ_ONLY, "Financial highlights", "highlights summary consensus statements overview", "Financial highlights and consensus in a multi-tab statements layout."],
    ["INS", [], "security", EQ_ONLY, "Insider trades", "insiders directors trades transactions form4", "Trades by directors, controlling holders and related persons reported to the regulator."],
    ["FHLD", [], "security", EQ_ONLY, "Funds holding the stock", "fund holders cvm portfolios positions holdings", "Funds that hold the stock from monthly fund portfolio filings, with changes."],
    ["FHLDU", [], "security", EQ_ONLY, "US fund holders", "fund holders nport etf positions us", "US mutual fund and ETF positions in the stock from quarterly N-PORT filings."],
    ["RELS", [], "security", EQ_ONLY, "Related securities", "related securities share classes capital structure debt", "Other listed instruments of the same issuer: share classes, units, debt and depositary receipts."],
    ["IDS", [], "security", EQ_ONLY, "Identifier map", "identifiers isin cnpj cik figi lei mapping", "Map of the security's and company's identifiers, each with its source and confidence."],
    ["CNPJ", [], "security", EQ_ONLY, "Company registry (Brazil)", "cnpj registry receita company group partners", "Brazilian federal company registry data for listed companies and their groups."],
    ["RATG", [], "security", EQ_ONLY, "Company credit ratings", "ratings credit agency issuer rating", "Credit rating agency reports the company filed with the regulator."],
    ["BANKS", [], "global", NONE, "Brazilian banks", "banks capital credit balance sheet ifdata", "Balance sheet, profit, regulatory capital and credit of Brazilian bank conglomerates."],
    ["GOVC", [], "security", EQ_ONLY, "Government contracts", "government contracts procurement public sector supplier", "Public contracts where the company is the supplier: revenue exposure to government."],
    ["CO2", [], "security", EQ_ONLY, "Emissions by asset", "emissions co2 carbon climate esg", "Company emitting assets and estimated greenhouse-gas emissions by sector and country."],
    ["SKPI", [], "either", EQ_ONLY, "Regulator sector KPIs", "sector kpi regulator operating monthly", "Monthly operating KPIs from Brazilian regulators' open data by sector."],
    ["SETOR", [], "either", EQ_ONLY, "Sector panel", "sector industry peers panel b3", "B3 sector panel: the sector's companies with performance and fundamentals."],
    ["EST", [], "security", EQ_ONLY, "Own estimates and surprise", "own estimates surprise forecast analyst", "The user's own (or named analysts') estimates with surprise against reported results."],
    ["MODL", [], "security", EQ_ONLY, "Estimates model", "estimates model metrics periods consensus", "Per-metric, per-period model built from the estimates recorded in EST."],
    ["ERNM", [], "security", EQ_ONLY, "Earnings implied move", "earnings implied move straddle options reaction", "Option-implied earnings move against the stock's past earnings-day moves."],
    ["WACC", [], "security", EQ_ONLY, "Cost of capital", "wacc capm cost equity debt discount", "Cost of capital: CAPM cost of equity, after-tax cost of debt and weighted average."],
    ["DCF", [], "security", EQ_ONLY, "Discounted cash flow", "dcf valuation intrinsic fcff fair value", "Discounted cash flow valuation of the firm from its trailing statements."],
    ["DCFMC", [], "security", EQ_ONLY, "DCF Monte Carlo", "dcf monte carlo simulation distribution valuation", "Distribution of value per share when the DCF drivers vary at random."],
    ["FFLD", [], "security", EQ_ONLY, "Valuation football field", "football field valuation ranges methods", "Value-per-share ranges from several methods compared with the current price."],
    ["SCORE", [], "security", EQ_ONLY, "Fundamental scores", "piotroski altman beneish scores quality", "Piotroski, Altman and Beneish scores by fiscal year with each component shown."],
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
    ["GLIB", [], "global", NONE, "Saved chart library", "saved charts library graphs maps gallery", "Library of saved charts: open by number, edit title, securities and tags."],
    ["SEAS", [], "security", PRICED, "Seasonality chart", "seasonality seasonal yearly pattern calendar", "Each calendar year's path rebased to the prior year-end, with the current year highlighted."],
    ["CIX", [], "global", NONE, "Custom basket index", "custom index basket weights rebalance", "Index built from any basket of securities with a chosen weighting and rebalance."],
    ["CORR", [], "either", PRICED, "Correlation", "correlation pair returns rolling beta", "Correlation, beta and rolling correlation of two securities' returns."],
    ["CORM", [], "global", NONE, "Correlation matrix", "correlation matrix heatmap clustered cluster", "Clustered heat map of pairwise return correlations across a list."],
    ["REG", [], "global", NONE, "Regression", "regression ols gls linear statistics", "Linear regression of one series on others, with diagnostics."],
    ["SDIAG", [], "either", PRICED, "Statistical diagnostics", "diagnostics stationarity normality autocorrelation adf", "Stationarity, normality and autocorrelation tests on any series."],
    ["DRAW", [], "either", PRICED, "Drawdown stress signal", "drawdown stress signal risk composite", "Composite 0-100 stress signal for an index or security from transparent components."],
    ["VOLS", [], "either", PRICED, "Volatility state", "volatility regime garch calm stress", "Calm, transition or stress volatility state from a GARCH model."],
    ["ANOM", [], "global", NONE, "Abnormal moves", "abnormal moves zscore outliers unusual", "Scan of the last session for moves unusual against each security's own history."],
    ["EVTS", [], "either", PRICED, "Event study", "event study abnormal returns car market model", "Market-model abnormal returns around a list of event dates."],
    ["FCST", [], "either", ANY, "Time-series forecast", "forecast arima ets projection series", "Univariate forecast of any macro series or price with confidence bands."],
    ["BENCH", [], "global", NONE, "Factor bench", "factor test signal quantiles ic", "Tests whether a signal ranks next-month returns, for how long and at what turnover."],
    ["NEFIN", [], "global", NONE, "Brazil academic factors", "nefin factors smb hml wml brazil", "Daily Brazilian equity risk factors published by an academic research center."],
    ["FAMA", [], "global", NONE, "Fama-French factors", "fama french factors momentum library", "Published Fama-French factor returns for the US and other regions."],
    ["FCTR", [], "global", NONE, "Brazil factors", "factors long short brazil value momentum", "Long-short monthly factor portfolios built from Brazilian stocks."],
    ["TSCR", [], "global", NONE, "Technical screen", "technical screen rsi crossover breakout", "Screen of a list or index for technical conditions such as crossovers and breakouts."],
    ["RRG", [], "global", NONE, "Relative rotation graph", "relative rotation rrg momentum strength", "Relative strength and momentum of securities against a benchmark, with trails."],
    ["RMAP", [], "global", NONE, "Multi-asset regime map", "regime map trend volatility multi asset", "Trend and volatility regime of several assets on one map."],
    ["REGM", [], "either", PRICED, "Market regimes", "regimes hidden markov hmm states", "Market regimes from a hidden Markov model fitted to returns."],
    ["PAIR", [], "either", PRICED, "Pairs and cointegration", "pairs cointegration spread hedge ratio", "Hedge ratio, cointegration test and spread z-score for two securities."],
    ["HYPO", [], "global", NONE, "Hypothesis tester", "hypothesis test event condition significance", "Tests a trading hypothesis as an event study, from plain-language text or a form."],
    ["OBT", [], "security", EQ_ETF, "Option strategy back-test", "option backtest covered call protective put straddle", "Monthly-rolled back-test of simple option strategies on a stock."],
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
    ["GC", [], "either", CURVE, "Curves", "yield curve term structure"],
    ["WIRP", [], "global", NONE, "World interest rate probabilities", "rates probabilities central bank fed ecb"],
    ["GTM", [], "global", NONE, "Global trade monitor", "trade flows tariffs"],
    ["MECO", ["ECO"], "global", NONE, "Macro economics", "fomc macro economy gdp cpi inflation employment"],
    ["CENB", [], "global", NONE, "Central banks", "central bank copom selic ecb fed policy rate decisions"],
    ["COT", [], "security", COT_SET, "Commitments of traders", "positioning cftc futures"],
    ["MAP", [], "global", NONE, "Geo map", "globe geography world"],
    ["BRDTH", [], "global", NONE, "Market breadth", "breadth advance decline highs lows", "Advances, declines, new highs and lows and the A/D line of a market."],
    ["GMM", [], "global", NONE, "Global macro movers", "movers global macro cross asset", "Biggest gainers and losers across asset classes for the day, month and year."],
    ["DSET", [], "global", NONE, "Dataset library", "datasets library energy trade statistics", "Library of public datasets (energy, trade, agriculture, macro) with charts and tables."],
    ["FII", [], "security", EQ_ETF, "Real-estate fund", "fii real estate fund reit yield nav", "Sheet of a Brazilian listed real-estate fund: registry, yield, NAV and distributions."],
    ["FIIS", [], "global", NONE, "Real-estate fund list", "fii list screen reit segment yield", "All Brazilian listed real-estate funds with segment, price, NAV and yield."],
    ["FIIM", [], "either", EQ_ETF, "Real-estate fund monthly reports", "fii monthly report regulator holders", "Monthly reports real-estate funds file with the regulator."],
    ["FUND", [], "security", EQ_ETF, "Listed fund", "fund listed fiagro fidc fip infra", "Sheet of a listed non-real-estate fund: registry, NAV, distributions and portfolio."],
    ["FUNDS", [], "global", NONE, "Listed fund list", "funds list fiagro fidc fip infra", "Listed funds by type with price, NAV, net assets, holders and fees."],
    ["FFLOW", [], "global", NONE, "Fund net flows", "fund flows subscriptions redemptions net", "Net subscriptions minus redemptions of registered funds by class and month."],
    ["FSCR", [], "global", NONE, "Fund screener", "fund screener filter liquidity", "Screener of exchange-listed funds by price, change, liquidity and size."],
    ["FCOMP", [], "security", EQ_ETF, "Fund holdings", "fund holdings look through composition", "A fund's or ETF's holdings in a month with weight, value and quantity."],
    ["ICOMP", [], "either", INDEX, "Index composition", "index composition constituents sectors etf", "An index's members and weights approximated from its tracking ETF."],
    ["MEMB", [], "either", INDEX, "Index members", "index members constituents portfolio ibovespa", "The official daily portfolio of a B3 index with weights and sectors."],
    ["CROWD", [], "either", EQ_ONLY, "Fund money by company", "fund ownership crowding positions money", "How much all registered funds hold in each company and the month's net change."],
    ["SWAP", [], "global", NONE, "Swap rates", "swap rates di pre ipca sofr", "Swap rates by tenor for Brazil and the US."],
    ["BOND", [], "either", BND_ONLY, "Government bond pricer", "bond price yield duration ltn ntn", "Prices Brazilian treasury bonds on business-day/252 with cash flows and duration."],
    ["TD", [], "global", NONE, "Retail treasuries", "tesouro direto retail treasury rates", "Retail treasury bond rates and prices with a pricing check."],
    ["DEB", [], "global", NONE, "Corporate debentures", "debentures cri cra corporate bonds", "Brazilian debentures and their trades, searchable by issuer, code or ticker."],
    ["AUCT", [], "global", NONE, "Government bond auctions", "auctions treasury bid cover issuance", "US and Brazilian treasury auction results and calendar."],
    ["CRED", [], "global", NONE, "Credit spreads", "credit spreads oas high yield grade", "Credit spreads by rating and region with changes."],
    ["CRPR", [], "global", NONE, "Sovereign credit ratings", "sovereign ratings country outlook", "Long-term foreign-currency sovereign ratings with outlook and action dates."],
    ["TERMP", [], "global", NONE, "Term premium and policy rules", "term premium real rate taylor rule", "Treasury term premium, real rates and policy-rule estimates."],
    ["TRACE", [], "global", NONE, "Bond market volumes", "bond volumes trace corporate trading", "Public bond market trading volumes and breadth."],
    ["LIQ", [], "global", NONE, "Liquidity", "liquidity adtv days to liquidate global", "Portfolio, market and global liquidity views."],
    ["FLOW", [], "global", NONE, "Investor and FX flows", "flows foreign investors fx flow", "Exchange flows by investor type and the central bank's FX flow."],
    ["FEDS", [], "global", NONE, "Fed sentiment", "fed sentiment hawkish dovish speeches", "Hawkish/dovish reading of central bank statements, minutes and speeches."],
    ["CYCL", [], "global", NONE, "Global business cycles", "business cycle leading indicator quadrant", "Business-cycle quadrant by country from leading indicators."],
    ["NOWC", [], "global", NONE, "Activity nowcast", "nowcast activity gdp monthly brazil", "Nowcast of Brazil's monthly activity index from earlier releases."],
    ["WMA", [], "global", NONE, "Macro contributions", "contributions inflation components breakdown", "How much each component adds to the change of an index or aggregate."],
    ["ECFC", [], "global", NONE, "Economic forecasts", "economic forecasts projections gdp inflation", "Economic projections by country and region from published forecasts."],
    ["BECO", [], "global", NONE, "Economics hub", "economics hub indicators models dashboard", "Economics hub with in-house indicators, models and the main releases."],
    ["FEDM", [], "global", NONE, "New York Fed markets", "sofr effr repo soma dealers", "Reference rates, reverse repo, central bank holdings and dealer statistics."],
    ["ALT", [], "global", NONE, "Brazil alternative activity data", "alternative activity exports energy traffic", "Alternative indicators of Brazilian activity: trade, energy, traffic and more."],
    ["FORM", [], "global", NONE, "Macro formula workbench", "formulas series workbench expressions transform", "Formulas over any macro series: arithmetic, transforms and rebasing."],
    ["BAS", [], "either", EQ_ETF_FUT, "Broker activity summary", "broker activity b3 flow corretoras volume", "B3 broker activity summary and investor-type market flow."],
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
    ["COMM", [], "global", NONE, "Commodity product catalog", "commodities products futures contracts catalog", "Catalog of listed futures, commodity contracts and computed spreads."],
    ["CT", [], "security", COMMODITY, "Futures contract table", "futures contracts expiries curve table", "All listed expiries of a future with price, volume and open interest."],
    ["CFVL", [], "either", COMMODITY, "Commodity fair values", "commodity fair value swaps strips", "Swap levels implied by futures for months, quarters and years."],
    ["FUTOPT", [], "security", COMMODITY, "Futures options", "futures options chain greeks b3", "Chain, greeks, implied volatility and open interest of options on futures."],
    ["OPTA", [], "security", OPT_LIKE, "Aggregated options analysis", "options put call ratio max pain aggregate", "Aggregate option metrics of an underlying: put/call ratio, open interest and max pain."],
    ["VXC", [], "global", NONE, "Volatility futures curve", "vix futures curve contango term structure", "Volatility index futures term structure with contango and backwardation."],
    ["DEFI", [], "global", NONE, "DeFi monitor", "defi tvl stablecoins protocols chains", "Decentralized-finance monitor: total value locked, chains, protocols and stablecoins."],
    ["DVOL", [], "either", CRYPTO, "Crypto implied volatility", "crypto volatility dvol deribit implied", "Crypto implied-volatility index against realized volatility, with the option surface."],
    ["USD", [], "global", NONE, "Dollar monitor", "dollar index usd broad trade weighted", "Broad trade-weighted dollar index and its sub-indices."],
    ["FXFC", [], "either", CUR_ONLY, "FX forecasts", "fx forecasts survey consensus currency", "Published currency forecasts with the date of each."],
    ["FXFM", [], "either", CUR_ONLY, "FX forecast model", "fx probability distribution range model", "Probability ranges of a currency pair by date from implied or historical volatility."],
    ["FRD", [], "either", CUR_ONLY, "FX forwards", "forward points fx implied rates", "Forward points and outright rates of a currency pair by tenor."],
    ["BRMFX", [], "global", NONE, "Macro, FX and crypto search", "macro fx crypto series search", "Search macro series, currency pairs and crypto assets with portfolio valuation."],
    ["SDRV", [], "global", NONE, "OTC derivatives volumes", "otc derivatives volumes swaps repository", "Publicly reported OTC derivatives volumes by asset class."],
    ["YASQ", [], "security", BND_ONLY, "Bond theoretical value", "bond theoretical value yield spread curve", "Theoretical bond value on a curve with yield, spread and risk measures."],
    ["CDSW", [], "global", NONE, "CDS pricer", "cds credit default swap upfront hazard", "Credit default swap pricing: spread, upfront, hazard rate and risk."],
    ["SWPM", [], "global", NONE, "Swap valuation", "swap valuation dv01 cash flows ois", "Swap value, DV01 and cash flows for fixed-float swaps."],
    ["OPOS", [], "security", OPOS_CLASSES, "Options positioning", "options positioning gamma flip max pain walls dealer exposure", "Dealer gamma and delta exposure, gamma flip, max pain and open-interest walls."],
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
    ["MNA", [], "global", NONE, "M&A deal scanner", "mergers acquisitions deals takeover filings", "Mergers and acquisitions grouped into deals from regulators' filings."],
    ["ALTD", [], "security", EQ_ONLY, "Company alternative data", "alternative data company kpi web", "Alternative datasets for a company compared with the KPIs it reports."],
    ["ATTN", [], "either", EQ_ONLY, "Public attention", "attention pageviews wikipedia interest", "Public attention proxy from daily encyclopedia page views."],
    ["REGS", [], "global", NONE, "Regulatory affairs", "regulatory rules policy consultations sanctions", "Rules, proposals, consultations and policy signals from regulators and governments."],
    ["SMF", [], "global", NONE, "Consumer spending data", "consumer spending card panel categories", "Spending by category from public panels and imported card-panel feeds."],
    ["BI", [], "global", NONE, "Industry research", "industry research sector feeds analysis", "Industry research and data from public feeds, by sector."],
    ["BNEF", [], "global", NONE, "Energy transition research", "energy transition renewables research power", "Energy transition research and data from public sources."],
    ["NSIG", [], "either", EQ_ONLY, "News signals", "news signals coverage acceleration sentiment", "Securities whose news coverage accelerates against their own baseline."],
    ["ALRT", [], "global", NONE, "Material fact alerts", "material facts 8k filings alerts disclosures", "Logs every new filing (material facts, 8-K) of watchlist securities."],
    ["PRED", [], "global", NONE, "Prediction markets board", "prediction markets kalshi polymarket odds probability ladder compare", "Unified read-only prediction-market board across Polymarket and Kalshi."],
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
    ["ALOC", [], "global", NONE, "Target allocation", "allocation model portfolio target bands rebalance", "Model portfolio with target weights, tolerance bands and rebalancing trades."],
    ["VTGT", [], "global", NONE, "Volatility targeting", "vol targeting position sizing risk budget", "Position sizes for a target annual volatility."],
    ["PLAN", [], "global", NONE, "Financial planning", "retirement planning goals monte carlo", "Monte Carlo simulation of a savings and retirement plan."],
    ["LOOK", [], "global", NONE, "Portfolio look-through", "look through exposure funds portfolio", "Final portfolio exposure with the funds opened into their holdings."],
    ["RMSI", [], "global", NONE, "Idea pipeline", "ideas pipeline research stages buyside", "Pipeline of investment ideas grouped by stage."],
    ["RMST", [], "security", EQ_ONLY, "Research tearsheet", "tearsheet research summary notes kpis", "Research tearsheet of a security from custom fields, notes and KPIs."],
    ["UDF", [], "either", EQ_ONLY, "Custom data fields", "custom fields user defined history", "User-defined fields with each security's values and history."],
    ["AIOD", [], "security", EQ_ONLY, "Automated security summary", "summary automated headline template", "Template-written summary of a security from the data the terminal already has."],
    ["BRIEF", [], "global", NONE, "Morning brief", "morning brief briefing daily edition", "A daily briefing edition in sections: agenda, macro, markets and highlights."],
    ["WATCH", [], "global", NONE, "AI watchers", "watchers ai monitors inbox automation", "AI watchers that work in the background and report to an inbox."],
    ["RPT", [], "either", EQ_ONLY, "Research reports", "research reports ai analysts writeup", "AI-written research reports from the terminal's own data."],
  ],
];

export const COMMANDS: readonly CommandSpec[] = ROWS.flatMap((rows, domainIndex) =>
  rows.map(([code, aliases, scope, assetClasses, title, keywords, description]): CommandSpec => ({
    code,
    aliases,
    domain: DOMAINS[domainIndex] as DomainName,
    domainIndex,
    scope,
    assetClasses,
    title,
    keywords: keywords.split(" "),
    ...(description === undefined ? {} : { description }),
  })),
);

export const COMMAND_COUNT = 219;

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
