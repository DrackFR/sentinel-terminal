//! Shell and tools batch I (PersonalBB parity): the wire DTOs of the Desktop-only ops behind
//! `FLDS`, `CLOCK`, `SNAP`, `XL` and `IMPORT`.
//!
//! * `fields.catalog`: the dictionary of the data fields Sentinel serves (`FLDS`), with the
//!   function that shows each one and whether it is the source's value or computed here.
//! * `market.clock`: world market clocks with each exchange's session phase (`CLOCK`), from
//!   the core market calendars (SPEC-0028).
//! * `snapshot.manage`: reproducible table snapshots of a panel (`SNAP`): canonical JSON plus
//!   its SHA-256, kept by the host.
//! * `table.export`: a panel table written by the host as a spreadsheet file (`XL`).
//! * `prices.import`: manual B3 COTAHIST import of daily bars (`IMPORT`); the host only reads
//!   files the user placed in its import folder (B3 forbids automated collection).
//!
//! FAV, RTN, GLIB, WL and the MKT board keep their documents in `user.state` (batch F).

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// `fields.catalog`.
pub const OP_FIELDS_CATALOG: &str = "fields.catalog";
/// `market.clock`.
pub const OP_MARKET_CLOCK: &str = "market.clock";
/// `snapshot.manage`.
pub const OP_SNAPSHOT_MANAGE: &str = "snapshot.manage";
/// `table.export`.
pub const OP_TABLE_EXPORT: &str = "table.export";
/// `prices.import`.
pub const OP_PRICES_IMPORT: &str = "prices.import";

/// Namespace of the snapshots (managed by `snapshot.manage` only; `user.state` refuses it).
pub const SNAPSHOTS_NS: &str = "snapshots";
/// Schema tag inside every snapshot document.
pub const SNAPSHOT_SCHEMA: &str = "sentinel.snapshot.v1";
/// Most snapshots kept.
pub const MAX_SNAPSHOTS: usize = 500;
/// Most columns of a snapshot or export.
pub const MAX_TABLE_COLUMNS: usize = 128;
/// Most rows of a snapshot or export.
pub const MAX_TABLE_ROWS: usize = 50_000;
/// Longest cell text.
pub const MAX_CELL_LEN: usize = 4_096;
/// Most tickers of one import run.
pub const MAX_IMPORT_ITEMS: usize = 100;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

fn is_text(s: &str, max: usize) -> bool {
    s.len() <= max && !s.chars().any(char::is_control)
}

// ------------------------------------------------------------------ fields.catalog

/// `fields.catalog` request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldsReq {
    /// Accent- and case-insensitive words, all of which must match (id, name, definition,
    /// source or function).
    #[serde(default)]
    pub query: String,
    /// Only this category (exact key), when set.
    #[serde(default)]
    pub category: Option<String>,
}

impl FieldsReq {
    /// # Errors
    /// [`CoreError::InvalidPayload`] for an over-long or control-character query.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !is_text(&self.query, 200) || !self.category.as_deref().is_none_or(|c| is_text(c, 64)) {
            return Err(wire_error("fields.catalog: bad query"));
        }
        Ok(())
    }
}

/// Where a field's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldBasis {
    /// The value as the source published it.
    Source,
    /// Computed by Sentinel from source values.
    Computed,
    /// A third party's estimate or consensus passed through.
    ThirdParty,
}

/// One dictionary entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub unit: String,
    /// `tick`, `intraday`, `daily`, `quarterly`, `annual`, `event`, `static`.
    pub freq: String,
    /// `US`, `BR`, `Global`, …
    pub markets: String,
    pub source: String,
    pub basis: FieldBasis,
    /// The function that shows it (`DES`, `FA`, …).
    pub function: String,
    pub definition: String,
}

/// Count of one category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldCategoryDto {
    pub key: String,
    pub count: u32,
}

/// `fields.catalog` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldsResp {
    pub fields: Vec<FieldDto>,
    /// Every category with its count in the whole dictionary.
    pub categories: Vec<FieldCategoryDto>,
    /// Size of the whole dictionary.
    pub total: u32,
}

/// One static dictionary row: id, name, category, unit, freq, markets, source, basis,
/// function, definition.
pub type FieldRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    FieldBasis,
    &'static str,
    &'static str,
);

use FieldBasis::{Computed as C, Source as S, ThirdParty as T};

/// The fields Sentinel serves, grouped by category.
pub const FIELDS: &[FieldRow] = &[
    // Price
    ("PX_LAST", "Last price", "Price", "ccy", "intraday", "US, BR, Global", "Yahoo (personal use), brapi, Tiingo", S, "QM", "Last traded price (delayed or end of day; the freshness badge says which)."),
    ("PX_OPEN", "Open", "Price", "ccy", "daily", "US, BR", "brapi, Tiingo, B3 COTAHIST", S, "G", "First trade of the session (raw, unadjusted)."),
    ("PX_HIGH", "High", "Price", "ccy", "daily", "US, BR", "brapi, Tiingo, B3 COTAHIST", S, "G", "Highest trade of the session."),
    ("PX_LOW", "Low", "Price", "ccy", "daily", "US, BR", "brapi, Tiingo, B3 COTAHIST", S, "G", "Lowest trade of the session."),
    ("PX_CLOSE", "Close", "Price", "ccy", "daily", "US, BR", "brapi, Tiingo, B3 COTAHIST", S, "HP", "Official close of the session (raw; split and total-return adjustments are applied on read)."),
    ("PX_VOLUME", "Volume", "Price", "shares", "daily", "US, BR", "brapi, Tiingo, B3 COTAHIST", S, "HP", "Units traded in the session."),
    ("PREV_CLOSE", "Previous close", "Price", "ccy", "daily", "US, BR, Global", "Yahoo (personal use), stored bars", S, "QM", "Close of the previous session."),
    ("CHG_NET_1D", "Change", "Price", "ccy", "intraday", "US, BR, Global", "computed", C, "QM", "Last price minus the previous close."),
    ("CHG_PCT_1D", "Change %", "Price", "%", "intraday", "US, BR, Global", "computed", C, "QM", "Change over the previous close, in percent."),
    ("CHG_PCT_YTD", "YTD %", "Price", "%", "daily", "Global", "computed", C, "WEI", "Change since the last close of the previous year."),
    ("CHG_PCT_1M", "1M %", "Price", "%", "daily", "Global", "computed", C, "WEI", "Change over one month of sessions."),
    ("VOLATILITY_30D", "30-day volatility", "Risk", "%", "daily", "Global", "computed", C, "WEI", "Annualized standard deviation of 30 daily log returns."),
    ("MOV_AVG_50D", "50-day average", "Technical", "ccy", "daily", "Global", "computed", C, "GLCO", "Simple moving average of 50 daily closes."),
    ("MOV_AVG_200D", "200-day average", "Technical", "ccy", "daily", "Global", "computed", C, "GLCO", "Simple moving average of 200 daily closes."),
    ("PX_INTRADAY", "Intraday bars", "Price", "ccy", "intraday", "US, BR, Global", "Yahoo (personal use)", S, "GIP", "1, 5 and 15 minute bars; displayed only, never stored."),
    // Risk and returns
    ("BETA_ADJ", "Beta", "Risk", "x", "daily", "US, BR", "computed", C, "BETA", "Regression slope of the security's returns on the benchmark's."),
    ("RETURN_TOTAL", "Total return", "Risk", "%", "daily", "US, BR", "computed", C, "STAT", "Return over the window with dividends reinvested."),
    ("SHARPE_RATIO", "Sharpe ratio", "Risk", "x", "daily", "US, BR", "computed", C, "STAT", "Annualized excess return over annualized volatility."),
    ("MAX_DRAWDOWN", "Max drawdown", "Risk", "%", "daily", "US, BR", "computed", C, "STAT", "Largest peak-to-trough fall of the window."),
    // Fundamentals
    ("SALES_REV_TURN", "Revenue", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Revenue as filed (10-K/10-Q, DFP/ITR)."),
    ("NET_INCOME", "Net income", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Net income attributable to the parent, as filed."),
    ("EBIT", "Operating income", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Operating income as filed."),
    ("TOT_ASSET", "Total assets", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Balance-sheet total assets."),
    ("TOT_DEBT", "Total debt", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Short- plus long-term borrowings."),
    ("TOT_EQUITY", "Shareholders' equity", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "FA", "Equity attributable to the parent."),
    ("CF_CASH_FROM_OPER", "Operating cash flow", "Fundamentals", "ccy", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "CF", "Cash from operating activities."),
    ("FREE_CASH_FLOW", "Free cash flow", "Fundamentals", "ccy", "quarterly", "US, BR", "computed", C, "CF", "Operating cash flow minus capital expenditure."),
    ("EPS_DILUTED", "Diluted EPS", "Fundamentals", "ccy/share", "quarterly", "US", "SEC EDGAR", S, "FA", "Diluted earnings per share as filed."),
    ("SHARES_OUT", "Shares outstanding", "Fundamentals", "shares", "quarterly", "US, BR", "SEC EDGAR, CVM", S, "DES", "Shares outstanding on the filing's cover."),
    ("PE_RATIO", "P/E (trailing)", "Ratios", "x", "daily", "US, BR", "computed", C, "DES", "Last close over trailing twelve-month diluted EPS."),
    ("RETURN_ON_EQUITY", "ROE", "Ratios", "%", "quarterly", "US, BR", "computed", C, "RA", "Trailing net income over average equity."),
    ("GROSS_MARGIN", "Gross margin", "Ratios", "%", "quarterly", "US, BR", "computed", C, "RA", "Gross profit over revenue."),
    ("NET_DEBT_TO_EBITDA", "Net debt / EBITDA", "Ratios", "x", "quarterly", "US, BR", "computed", C, "RA", "Net debt over trailing EBITDA."),
    ("KPI_SUMMARY", "Operating KPIs", "Fundamentals", "mixed", "quarterly", "US, BR", "computed", C, "KPI", "Growth, margin and return KPIs from stored filings."),
    // Estimates and events
    ("BEST_TARGET_PRICE", "Analyst target price", "Estimates", "ccy", "daily", "US, BR", "Yahoo (personal use)", T, "ANR", "Mean analyst price target (consensus, passed through)."),
    ("BEST_EPS", "EPS estimate", "Estimates", "ccy/share", "daily", "US, BR", "Yahoo (personal use)", T, "EE", "Consensus EPS estimate for the period."),
    ("EARN_SURPRISE_PCT", "Earnings surprise", "Estimates", "%", "event", "US, BR", "Yahoo (personal use)", T, "ERN", "Reported EPS against the consensus."),
    ("DVD_HIST", "Dividend history", "Dividends", "ccy/share", "event", "US, BR", "Yahoo (personal use)", S, "DVD", "Cash distributions with ex-dates."),
    ("SHORT_INT", "Short interest", "Ownership", "shares", "event", "US", "Yahoo (personal use)", S, "SI", "Shares sold short at the last settlement."),
    ("HOLDERS", "Top holders", "Ownership", "%", "quarterly", "US", "Yahoo (personal use)", S, "HDS", "Largest institutional and fund holders."),
    ("EVT_CALENDAR", "Corporate events", "Events", "date", "event", "US, BR", "SEC EDGAR, CVM, Yahoo (personal use)", S, "EVT", "Earnings dates, filings and meetings."),
    ("IPO_CALENDAR", "IPO calendar", "Events", "date", "event", "US", "Nasdaq.com (personal use)", S, "IPO", "Upcoming and recent US IPOs."),
    ("HALT_STATUS", "Trading halts", "Events", "status", "intraday", "US", "Nasdaq Trader", S, "HALT", "Current and recent trading halts."),
    // Macro and rates
    ("UST_PAR_YIELD", "Treasury par yields", "Rates", "%", "daily", "US", "FRED", S, "GC", "Constant-maturity Treasury yields by tenor."),
    ("DI1_CURVE", "DI1 futures curve", "Rates", "%", "daily", "BR", "B3 via brapi", S, "GC", "DI1 futures implied rates by maturity."),
    ("SELIC_TARGET", "Selic target", "Rates", "%", "event", "BR", "BCB SGS", S, "CENB", "Copom Selic target rate."),
    ("FED_FUNDS", "Fed funds target", "Rates", "%", "event", "US", "FRED", S, "CENB", "FOMC target range."),
    ("WIRP_PROB", "Implied policy path", "Rates", "%", "daily", "US, BR", "computed", C, "WIRP", "Policy-move probabilities implied by futures."),
    ("FOCUS_MEDIAN", "Focus median", "Macro", "mixed", "event", "BR", "BCB Focus", T, "FOCUS", "Market expectation medians of the BCB Focus survey."),
    ("ECO_RELEASE", "Economic releases", "Macro", "mixed", "event", "US, BR", "BCB, IBGE, FRED", S, "MECO", "Released values with revisions and as-of view."),
    ("ECO_CALENDAR", "Release calendar", "Macro", "date", "event", "US, BR", "IBGE, FRED", S, "ECAL", "Scheduled releases; Released only on a stored first print."),
    // FX, crypto, derivatives
    ("FX_SPOT", "FX spot", "FX", "rate", "intraday", "Global", "Yahoo (personal use), BCB PTAX", S, "FX", "Spot rates of majors and BRL crosses."),
    ("PTAX", "PTAX", "FX", "BRL", "daily", "BR", "BCB", S, "FX", "BCB reference rate for USD and EUR."),
    ("CRYPTO_INDEX", "Crypto spot index", "Crypto", "USD", "intraday", "Global", "Binance", S, "CRYP", "Binance USD-M spot index price."),
    ("FUNDING_RATE", "Funding rate", "Crypto", "%", "intraday", "Global", "Binance, Hyperliquid", S, "HYPE", "Perpetual funding rate per interval."),
    ("OPEN_INTEREST", "Open interest", "Derivatives", "contracts", "intraday", "Global", "Binance, Hyperliquid, Yahoo (personal use)", S, "OMON", "Open contracts of a perpetual or option."),
    ("IVOL", "Implied volatility", "Derivatives", "%", "intraday", "US", "Yahoo (personal use)", S, "OVD", "Option implied volatility from the chain."),
    ("OPT_THEO", "Option fair value", "Derivatives", "ccy", "static", "US", "computed", C, "OVME", "Black-Scholes-Merton value and greeks."),
    ("PRED_PROB", "Event probability", "Events", "%", "intraday", "Global", "Polymarket, Kalshi (personal use)", S, "POLY", "Prediction-market price of an outcome."),
    ("CMDTY_FRONT", "Front-month future", "Commodities", "unit", "intraday", "Global", "Yahoo (personal use), FRED", S, "GLCO", "Front-month commodity futures."),
    ("INDEX_LEVEL", "Index level", "Indices", "points", "intraday", "Global", "Yahoo (personal use), FRED", S, "WEI", "Cash index level."),
    ("NEWS_STORY", "News story", "News", "text", "event", "Global", "Central-bank feeds, Yahoo (personal use)", S, "N", "Headline, source and time of a story."),
];

/// Lower-cases and strips the accents of Latin letters (for accent-insensitive search).
#[must_use]
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

/// Answers a `fields.catalog` request from [`FIELDS`] (pure).
#[must_use]
pub fn search_fields(req: &FieldsReq) -> FieldsResp {
    let words: Vec<String> = fold(&req.query)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut categories: Vec<FieldCategoryDto> = Vec::new();
    for row in FIELDS {
        match categories.iter_mut().find(|c| c.key == row.2) {
            Some(c) => c.count += 1,
            None => categories.push(FieldCategoryDto {
                key: row.2.to_owned(),
                count: 1,
            }),
        }
    }
    let fields = FIELDS
        .iter()
        .filter(|r| req.category.as_deref().is_none_or(|c| c == r.2))
        .filter(|r| {
            let hay = fold(&format!("{} {} {} {} {}", r.0, r.1, r.9, r.6, r.8));
            let hay = hay.replace('_', " ");
            words
                .iter()
                .all(|w| hay.contains(w.as_str()) || hay.contains(&w.replace('_', " ")))
        })
        .map(|r| FieldDto {
            id: r.0.to_owned(),
            name: r.1.to_owned(),
            category: r.2.to_owned(),
            unit: r.3.to_owned(),
            freq: r.4.to_owned(),
            markets: r.5.to_owned(),
            source: r.6.to_owned(),
            basis: r.7,
            function: r.8.to_owned(),
            definition: r.9.to_owned(),
        })
        .collect();
    FieldsResp {
        fields,
        categories,
        total: FIELDS.len() as u32,
    }
}

// ------------------------------------------------------------------ market.clock

/// `market.clock` request: every market when `markets` is empty.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketClockReq {
    /// Market ids (`XNYS`, `BVMF`, `FX`, `GLBX`, …).
    #[serde(default)]
    pub markets: Vec<String>,
}

impl MarketClockReq {
    /// # Errors
    /// [`CoreError::InvalidPayload`] for more than 64 ids or a malformed id.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.markets.len() > 64
            || self.markets.iter().any(|m| {
                !(2..=8).contains(&m.len()) || !m.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        {
            return Err(wire_error("market.clock: bad market id"));
        }
        Ok(())
    }
}

/// One market's clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketClockDto {
    pub id: String,
    pub name: String,
    /// IANA zone.
    pub zone: String,
    /// Local wall-clock date and time, `YYYY-MM-DDTHH:MM:SS`.
    pub local: String,
    /// UTC offset, `+09:00`.
    pub utc_offset: String,
    /// `open`, `before_open`, `break`, `after_close`, `weekend` or `holiday`.
    pub phase: String,
    /// RFC 3339 UTC.
    pub next_open: String,
    /// RFC 3339 UTC, while open.
    pub next_close: Option<String>,
    /// Local sessions, `HH:MM-HH:MM`.
    pub sessions: Vec<String>,
    /// `full`, `approximate` or `not_modelled`.
    pub coverage: String,
}

/// `market.clock` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketClockResp {
    /// RFC 3339 UTC of the host clock.
    pub now: String,
    pub markets: Vec<MarketClockDto>,
    /// Requested ids no calendar knows.
    pub unknown: Vec<String>,
}

// ------------------------------------------------------------------ tables

/// A table taken from a panel: header and text cells (`None` = empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableDto {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

impl TableDto {
    /// # Errors
    /// [`CoreError::InvalidPayload`] for an empty header, too many columns or rows, a row
    /// wider than the header or an over-long cell.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.columns.is_empty() || self.columns.len() > MAX_TABLE_COLUMNS {
            return Err(wire_error("table: 1 to 128 columns"));
        }
        if self.rows.len() > MAX_TABLE_ROWS {
            return Err(wire_error("table: too many rows"));
        }
        if self.columns.iter().any(|c| c.len() > 256) {
            return Err(wire_error("table: column name too long"));
        }
        for row in &self.rows {
            if row.len() > self.columns.len() {
                return Err(wire_error("table: row wider than the header"));
            }
            if row.iter().flatten().any(|cell| cell.len() > MAX_CELL_LEN) {
                return Err(wire_error("table: cell too long"));
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ snapshot.manage

/// `snapshot.manage` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SnapshotReq {
    /// Every snapshot's metadata, newest first.
    List,
    /// Takes a snapshot.
    Put {
        /// The panel's command line (`PETR4 B3 FA`).
        command: String,
        title: String,
        /// Provenance shown by the panel (source, freshness).
        source: String,
        table: TableDto,
    },
    /// One snapshot with its document.
    Get {
        id: u64,
    },
    /// Recomputes the SHA-256 of the stored document.
    Verify {
        id: u64,
    },
    Delete {
        id: u64,
    },
    /// Writes the snapshot to the exports folder as `json` (the hashed document) or `csv`.
    Export {
        id: u64,
        format: ExportFormat,
    },
}

impl SnapshotReq {
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Put {
                command,
                title,
                source,
                table,
            } => {
                if command.is_empty() || !is_text(command, 256) {
                    return Err(wire_error("snapshot.manage: bad command"));
                }
                if !is_text(title, 256) || !is_text(source, 512) {
                    return Err(wire_error("snapshot.manage: bad title or source"));
                }
                table.validate()
            }
            Self::Export { format, .. } if *format == ExportFormat::Tsv => {
                Err(wire_error("snapshot.manage: export json or csv"))
            }
            _ => Ok(()),
        }
    }
}

/// Metadata of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotMetaDto {
    pub id: u64,
    /// RFC 3339 UTC.
    pub created_at: String,
    pub command: String,
    pub title: String,
    pub source: String,
    pub rows: u32,
    pub cols: u32,
    /// Lower-case hex SHA-256 of the document bytes.
    pub sha256: String,
    pub bytes: u64,
}

/// `snapshot.manage` answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotResp {
    /// `list`: every snapshot; `put` / `get` / `verify`: the one snapshot.
    pub items: Vec<SnapshotMetaDto>,
    /// `get`: the canonical document (exactly the hashed bytes).
    pub document: Option<String>,
    /// `verify`: whether the recomputed hash matches.
    pub verified: Option<bool>,
    /// `export`: the file written.
    pub path: Option<String>,
    /// Sum of the stored documents' sizes.
    pub total_bytes: u64,
    pub schema: String,
}

// ------------------------------------------------------------------ table.export

/// File format of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// UTF-8 with BOM, comma separated (Excel opens it directly).
    Csv,
    /// Tab separated (pastes into Excel cells).
    Tsv,
    /// The snapshot's canonical JSON (`snapshot.manage` only).
    Json,
}

/// `table.export` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TableExportReq {
    /// Writes the table under the exports folder.
    Write {
        /// File stem (sanitised by the host).
        name: String,
        format: ExportFormat,
        table: TableDto,
    },
    /// The exports folder's files, newest first.
    List,
}

impl TableExportReq {
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Write {
                name,
                format,
                table,
            } => {
                if name.is_empty() || !is_text(name, 128) {
                    return Err(wire_error("table.export: bad name"));
                }
                if *format == ExportFormat::Json {
                    return Err(wire_error("table.export: csv or tsv"));
                }
                table.validate()
            }
            Self::List => Ok(()),
        }
    }
}

/// One file of the exports folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportFileDto {
    pub name: String,
    pub bytes: u64,
    /// RFC 3339 UTC of the last modification, when known.
    pub modified: Option<String>,
}

/// `table.export` answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableExportResp {
    /// The exports folder.
    pub folder: String,
    /// `write`: the file written.
    pub path: Option<String>,
    /// `write`: the rows written.
    pub rows: u32,
    /// `list`: the folder's files.
    pub files: Vec<ExportFileDto>,
}

// ------------------------------------------------------------------ prices.import

/// One instrument to take from a COTAHIST file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportItemDto {
    /// Canonical FIGI the listing must resolve to.
    pub figi: String,
    /// B3 ticker (`PETR4`).
    pub ticker: String,
}

/// `prices.import` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PricesImportReq {
    /// The COTAHIST files in the import folder.
    List,
    /// Imports `items` from `file` (a name inside the import folder).
    Run {
        file: String,
        items: Vec<ImportItemDto>,
    },
}

/// `^COTAHIST_[A-Z0-9]{1,16}\.(ZIP|TXT)$`, case-insensitive: a bare file name.
#[must_use]
pub fn is_cotahist_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let Some(stem) = upper
        .strip_suffix(".ZIP")
        .or_else(|| upper.strip_suffix(".TXT"))
    else {
        return false;
    };
    let Some(tag) = stem.strip_prefix("COTAHIST_") else {
        return false;
    };
    (1..=16).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric())
}

impl PricesImportReq {
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::List => Ok(()),
            Self::Run { file, items } => {
                if !is_cotahist_name(file) {
                    return Err(wire_error(
                        "prices.import: the file must be a COTAHIST_*.ZIP or .TXT name",
                    ));
                }
                if items.is_empty() || items.len() > MAX_IMPORT_ITEMS {
                    return Err(wire_error("prices.import: 1 to 100 tickers"));
                }
                if items.iter().any(|i| {
                    crate::entity::Figi::parse(&i.figi).is_err()
                        || !(1..=12).contains(&i.ticker.len())
                        || !i.ticker.bytes().all(|b| b.is_ascii_alphanumeric())
                }) {
                    return Err(wire_error("prices.import: bad FIGI or ticker"));
                }
                Ok(())
            }
        }
    }
}

/// One file of the import folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportFileDto {
    pub name: String,
    pub bytes: u64,
}

/// Outcome of one instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportResultDto {
    pub ticker: String,
    pub figi: String,
    /// Bars in the file for this ticker (round lot, cash market).
    pub found: u32,
    /// Bars written.
    pub written: u32,
    /// Bars skipped because storage already covers their dates (earliest bar wins).
    pub skipped_covered: u32,
    /// `YYYY-MM-DD` of the first and last bar written.
    pub first: Option<String>,
    pub last: Option<String>,
    /// Error code when this instrument failed (`IDENTITY_UNVERIFIED`, …).
    pub error: Option<String>,
}

/// `prices.import` answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricesImportResp {
    /// The import folder.
    pub folder: String,
    /// `list`: its COTAHIST files.
    pub files: Vec<ImportFileDto>,
    /// `run`: one entry per requested ticker.
    pub results: Vec<ImportResultDto>,
    /// `run`: quote records read from the file.
    pub records: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_search_is_accent_and_case_insensitive() {
        let all = search_fields(&FieldsReq::default());
        assert_eq!(all.total as usize, FIELDS.len());
        assert_eq!(all.fields.len(), FIELDS.len());
        let ids: std::collections::HashSet<_> = FIELDS.iter().map(|r| r.0).collect();
        assert_eq!(ids.len(), FIELDS.len(), "unique ids");
        let hit = search_fields(&FieldsReq {
            query: "DIVIDÉND".into(),
            category: None,
        });
        assert!(hit.fields.iter().any(|f| f.id == "DVD_HIST"));
        let cat = search_fields(&FieldsReq {
            query: String::new(),
            category: Some("Rates".into()),
        });
        assert!(cat.fields.iter().all(|f| f.category == "Rates"));
        assert!(!cat.fields.is_empty());
    }

    #[test]
    fn requests_validate() {
        assert!(is_cotahist_name("COTAHIST_A2024.ZIP"));
        assert!(is_cotahist_name("cotahist_d05122025.txt"));
        assert!(!is_cotahist_name("../COTAHIST_A2024.ZIP"));
        assert!(!is_cotahist_name("COTAHIST_A2024.exe"));
        let table = TableDto {
            columns: vec!["a".into()],
            rows: vec![vec![Some("1".into()), None]],
        };
        assert!(table.validate().is_err());
        assert!(MarketClockReq {
            markets: vec!["XNYS".into(), "../x".into()]
        }
        .validate()
        .is_err());
        assert!(PricesImportReq::Run {
            file: "COTAHIST_A2024.ZIP".into(),
            items: vec![]
        }
        .validate()
        .is_err());
    }
}
