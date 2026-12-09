//! Unofficial TradingView stock-screener connector (personal use only, owner decision
//! 2026-12-09; audit P-65).
//!
//! Ported from PersonalBB's `sources/tradingview_scanner.py`:
//! - **Endpoint:** `POST https://scanner.tradingview.com/<market>/scan` with
//!   `{"columns": [...], "filter": [...], "sort": {...}, "range": [0, n], "markets": [...],
//!   "symbols": {"symbolset": [...]} | {"tickers": [...]}, "price_conversion": {...}}`,
//!   answering `{"totalCount": n, "data": [{"s": "NASDAQ:AAPL", "d": [values in column order]}]}`.
//!   One call returns a whole market (or an index's members) with change, volume, market cap,
//!   sector and industry, so the monitors need a handful of calls per minute.
//! - **Personal-use compliance:** `provider.toml` declares `use_class = "personal_use"`;
//!   `providers.toml` enforces `fetch_mode = "opt_in_download"`, `default_enabled = false`.
//!   Every call goes through [`HttpGateway::post`] (limiter, breaker, fetch gate): with the
//!   `personal_use` setting off the gate refuses with [`ProviderError::OptInRequired`] and
//!   no transport call happens.
//! - **Shape drift:** a row whose `d` array length differs from the requested columns, or a
//!   body without `data`, is a parse error (PersonalBB semantics); an unknown column comes
//!   back as `null`, so callers treat a column that is null on every row as drift.
//! - **Point-in-time (Rule D3):** the screener publishes no announcement time: every row is
//!   stamped with the capture time (`captured_at`), never earlier. Values are display
//!   references and are never persisted.
//! - **No secrets:** anonymous requests with a browser-like `User-Agent` only.

use std::sync::Arc;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::clock::{system_clock, Clock};
use crate::personal::yahoo::BROWSER_USER_AGENT;

const PROVIDER: &str = "tradingview";

/// Embedded declarative `provider.toml` manifest.
pub const TRADINGVIEW_TOML: &str = include_str!("provider.toml");

/// Default scanner API root.
pub const DEFAULT_BASE_URL: &str = "https://scanner.tradingview.com";

/// Most rows one scan may ask for.
pub const MAX_SCAN_ROWS: usize = 5_000;

/// Scanner market paths this connector accepts (PersonalBB `MARKETS` + `global`).
pub const MARKETS: &[&str] = &[
    "global",
    "america",
    "brazil",
    "canada",
    "mexico",
    "uk",
    "germany",
    "france",
    "italy",
    "spain",
    "netherlands",
    "belgium",
    "switzerland",
    "sweden",
    "japan",
    "china",
    "hongkong",
    "taiwan",
    "korea",
    "india",
    "australia",
    // Futures (B3 DI1, CBOT fed funds) and government bond yields (`GC`, `WIRP`).
    "futures",
    "bonds",
];

/// The columns of a [`ScanQuote`], in request order.
pub const QUOTE_COLUMNS: [&str; 18] = [
    "name",
    "description",
    "close",
    "change",
    "volume",
    "Value.Traded",
    "market_cap_basic",
    "float_shares_outstanding",
    "total_shares_outstanding",
    "currency",
    "sector",
    "industry",
    "update_mode",
    "Perf.W",
    "Perf.1M",
    "Perf.YTD",
    "relative_volume_10d_calc",
    "type",
];

/// Connector configuration (no credentials).
#[derive(Debug, Clone)]
pub struct TradingViewConfig {
    /// Scanner API root (default [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// `User-Agent` header.
    pub user_agent: String,
}

impl Default for TradingViewConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            user_agent: BROWSER_USER_AGENT.to_owned(),
        }
    }
}

/// Right-hand side of a scan filter.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FilterValue {
    Number(f64),
    Text(String),
    Bool(bool),
    List(Vec<String>),
}

/// One `{"left", "operation", "right"}` scan filter.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScanFilter {
    pub left: String,
    pub operation: String,
    pub right: FilterValue,
}

impl ScanFilter {
    /// `left >= right`.
    #[must_use]
    pub fn at_least(left: &str, right: f64) -> Self {
        Self::new(left, "egreater", FilterValue::Number(right))
    }

    /// `left == right`.
    #[must_use]
    pub fn equals(left: &str, right: FilterValue) -> Self {
        Self::new(left, "equal", right)
    }

    /// `left ∈ right`.
    #[must_use]
    pub fn one_of(left: &str, right: &[&str]) -> Self {
        Self::new(
            left,
            "in_range",
            FilterValue::List(right.iter().map(|s| (*s).to_owned()).collect()),
        )
    }

    fn new(left: &str, operation: &str, right: FilterValue) -> Self {
        Self {
            left: left.to_owned(),
            operation: operation.to_owned(),
            right,
        }
    }
}

/// Restriction of a scan to an index's members or a ticker list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanSymbols {
    /// `{"symbolset": ["SYML:SP;SPX"]}`: the members of an index.
    SymbolSet(String),
    /// `{"tickers": ["SP:SPX"]}`: explicit listings.
    Tickers(Vec<String>),
}

/// One scan request.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRequest {
    /// Scanner path (`america`, `brazil`, `global`, …; one of [`MARKETS`]).
    pub market: &'static str,
    /// `markets` list; `None` = `[market]` (or the PersonalBB global list for `global`),
    /// `Some(vec![])` = none sent (index tickers on `global` are found only that way).
    pub markets: Option<Vec<&'static str>>,
    pub columns: Vec<&'static str>,
    pub filters: Vec<ScanFilter>,
    /// `(column, descending)`.
    pub sort: Option<(&'static str, bool)>,
    pub limit: usize,
    /// `price_conversion: usd` (money fundamentals in US$; prices stay in the listing currency).
    pub usd: bool,
    pub symbols: Option<ScanSymbols>,
}

/// Global market list (PersonalBB `GLOBAL_MARKETS`).
pub const GLOBAL_MARKETS: &[&str] = &[
    "america",
    "canada",
    "brazil",
    "mexico",
    "uk",
    "germany",
    "france",
    "netherlands",
    "switzerland",
    "italy",
    "spain",
    "sweden",
    "japan",
    "china",
    "hongkong",
    "taiwan",
    "korea",
    "india",
    "australia",
];

#[derive(Serialize)]
struct WireBody<'a> {
    columns: &'a [&'static str],
    filter: &'a [ScanFilter],
    options: WireOptions,
    range: [usize; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort: Option<WireSort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    price_conversion: Option<WireConversion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    symbols: Option<WireSymbols>,
}

#[derive(Serialize)]
struct WireOptions {
    lang: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WireSort {
    sort_by: &'static str,
    sort_order: &'static str,
}

#[derive(Serialize)]
struct WireConversion {
    to_currency: &'static str,
}

#[derive(Serialize)]
struct WireSymbols {
    #[serde(skip_serializing_if = "Option::is_none")]
    symbolset: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tickers: Option<Vec<String>>,
}

impl ScanRequest {
    /// The JSON body (PersonalBB `body()`).
    ///
    /// # Errors
    /// [`ProviderError::InvalidConfig`] for an unknown market, an empty column list, a
    /// limit of 0 or above [`MAX_SCAN_ROWS`], or a malformed symbol.
    pub fn body(&self) -> Result<Vec<u8>, ProviderError> {
        if !MARKETS.contains(&self.market) {
            return Err(ProviderError::InvalidConfig(
                "unknown tradingview scanner market".into(),
            ));
        }
        if self.columns.is_empty() || self.limit == 0 || self.limit > MAX_SCAN_ROWS {
            return Err(ProviderError::InvalidConfig(
                "tradingview scan needs columns and 1..=5000 rows".into(),
            ));
        }
        let markets = match &self.markets {
            None if self.market == "global" => Some(GLOBAL_MARKETS.to_vec()),
            None => Some(vec![self.market]),
            Some(list) if list.is_empty() => None,
            Some(list) => Some(list.clone()),
        };
        let symbols = match &self.symbols {
            None => None,
            Some(ScanSymbols::SymbolSet(set)) => {
                validate_symbol(set)?;
                Some(WireSymbols {
                    symbolset: Some(vec![set.clone()]),
                    tickers: None,
                })
            }
            Some(ScanSymbols::Tickers(list)) => {
                for t in list {
                    validate_symbol(t)?;
                }
                Some(WireSymbols {
                    symbolset: None,
                    tickers: Some(list.clone()),
                })
            }
        };
        let body = WireBody {
            columns: &self.columns,
            filter: &self.filters,
            options: WireOptions { lang: "en" },
            range: [0, self.limit],
            markets,
            sort: self.sort.map(|(col, desc)| WireSort {
                sort_by: col,
                sort_order: if desc { "desc" } else { "asc" },
            }),
            price_conversion: self.usd.then_some(WireConversion { to_currency: "usd" }),
            symbols,
        };
        sonic_rs::to_vec(&body)
            .map_err(|_| ProviderError::InvalidConfig("tradingview body encoding".into()))
    }
}

/// A listing or symbol-set id: `EXCHANGE:TICKER` or `SYML:EXCHANGE;SET`, ASCII
/// alphanumerics and `:;._-!&` only, at most 64 bytes.
///
/// # Errors
/// [`ProviderError::InvalidConfig`]; the text never echoes the input.
pub fn validate_symbol(symbol: &str) -> Result<(), ProviderError> {
    let ok = !symbol.is_empty()
        && symbol.len() <= 64
        && symbol.contains(':')
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":;._-!&".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(ProviderError::InvalidConfig(
            "malformed tradingview symbol".into(),
        ))
    }
}

/// One cell of a scanner row.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Number(f64),
    Text(String),
    Bool(bool),
    /// `null`, or a value of a shape the connector does not read (arrays, objects).
    Other(sonic_rs::Value),
}

impl Cell {
    /// A finite number.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    /// A non-empty text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(s) if !s.trim().is_empty() => Some(s.as_str()),
            _ => None,
        }
    }
}

/// One scanner row: the listing id and its cells in column order.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRow {
    /// `EXCHANGE:TICKER`.
    pub symbol: String,
    pub cells: Vec<Cell>,
}

/// A parsed scan answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanResult {
    /// `totalCount` (rows matching before the range cut).
    pub total: u64,
    pub columns: Vec<&'static str>,
    pub rows: Vec<ScanRow>,
    pub captured_at: Timestamp,
}

impl ScanResult {
    /// Index of `column` in the request.
    #[must_use]
    pub fn col(&self, column: &str) -> Option<usize> {
        self.columns.iter().position(|c| *c == column)
    }

    /// `true` when `column` is null (or unreadable) on every row: endpoint drift.
    #[must_use]
    pub fn all_null(&self, column: &str) -> bool {
        let Some(i) = self.col(column) else {
            return true;
        };
        !self.rows.is_empty()
            && self.rows.iter().all(|r| {
                r.cells
                    .get(i)
                    .is_none_or(|c| c.number().is_none() && c.text().is_none())
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireAnswer {
    total_count: Option<f64>,
    data: Option<Vec<WireRow>>,
}

#[derive(Deserialize)]
struct WireRow {
    s: Option<String>,
    d: Option<Vec<Cell>>,
}

/// Parses a scanner answer for `columns` (PersonalBB `parse()`).
///
/// # Errors
/// [`ProviderError::Parse`] when the shape changed: no `data`, a row without `s`/`d`, or a
/// `d` whose length differs from the column count.
pub fn parse_scan(
    body: &[u8],
    columns: &[&'static str],
    captured_at: Timestamp,
) -> Result<ScanResult, ProviderError> {
    let answer: WireAnswer = sonic_rs::from_slice(body).map_err(|e| {
        ProviderError::parse(
            PROVIDER,
            format!("scanner answer is not JSON ({:?})", e.classify()),
        )
    })?;
    let data = answer
        .data
        .ok_or_else(|| ProviderError::parse(PROVIDER, "scanner answer has no `data`"))?;
    let mut rows = Vec::with_capacity(data.len());
    for row in data {
        let (Some(symbol), Some(cells)) = (row.s, row.d) else {
            return Err(ProviderError::parse(
                PROVIDER,
                "scanner row without `s`/`d`",
            ));
        };
        if cells.len() != columns.len() {
            return Err(ProviderError::parse(
                PROVIDER,
                "scanner row column count differs from the request",
            ));
        }
        rows.push(ScanRow { symbol, cells });
    }
    let total = answer
        .total_count
        .filter(|t| t.is_finite() && *t >= 0.0)
        .map_or(rows.len() as u64, |t| t as u64);
    Ok(ScanResult {
        total,
        columns: columns.to_vec(),
        rows,
        captured_at,
    })
}

/// One equity listing read with [`QUOTE_COLUMNS`]. Prices are in the listing currency;
/// money fundamentals follow the request's `usd` flag.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanQuote {
    /// `EXCHANGE:TICKER`.
    pub symbol: String,
    /// Ticker (`name`).
    pub ticker: String,
    /// Company name (`description`).
    pub name: Option<String>,
    pub close: Option<f64>,
    /// Day change, percent (`change`).
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    /// Traded value of the day (`Value.Traded`).
    pub traded_value: Option<f64>,
    /// Company-level market cap (`market_cap_basic`).
    pub market_cap: Option<f64>,
    /// Float shares of this share class.
    pub float_shares: Option<f64>,
    /// Total shares of this share class.
    pub total_shares: Option<f64>,
    pub currency: Option<String>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    /// Vendor delay in minutes, from `update_mode` (`delayed_streaming_900` → 15).
    pub delay_minutes: Option<u32>,
    /// One-week performance, percent (`Perf.W`).
    pub perf_w: Option<f64>,
    /// One-month performance, percent (`Perf.1M`).
    pub perf_1m: Option<f64>,
    /// Year-to-date performance, percent (`Perf.YTD`).
    pub perf_ytd: Option<f64>,
    /// Volume over its 10-day average (`relative_volume_10d_calc`).
    pub rel_volume: Option<f64>,
    /// Listing type (`stock`, `dr`, `fund`, …).
    pub kind: Option<String>,
    pub known_at: Timestamp,
}

/// `delayed_streaming_900` → 15 minutes; `streaming`/`realtime` → 0; else `None`.
#[must_use]
pub fn delay_of_update_mode(mode: &str) -> Option<u32> {
    if let Some(secs) = mode.strip_prefix("delayed_streaming_") {
        return secs.parse::<u32>().ok().map(|s| s / 60);
    }
    match mode {
        "streaming" | "realtime" => Some(0),
        _ => None,
    }
}

impl ScanResult {
    /// Reads every row as a [`ScanQuote`] (the scan must have used [`QUOTE_COLUMNS`]).
    ///
    /// # Errors
    /// [`ProviderError::Parse`] when a quote column is missing from the request, or when
    /// `close` is null on every row (endpoint drift).
    pub fn quotes(&self) -> Result<Vec<ScanQuote>, ProviderError> {
        let mut idx = [0usize; QUOTE_COLUMNS.len()];
        for (slot, name) in idx.iter_mut().zip(QUOTE_COLUMNS) {
            *slot = self
                .col(name)
                .ok_or_else(|| ProviderError::parse(PROVIDER, "scan lacks a quote column"))?;
        }
        if self.all_null("close") {
            return Err(ProviderError::parse(
                PROVIDER,
                "scanner `close` is null on every row (drift)",
            ));
        }
        let out = self
            .rows
            .iter()
            .map(|row| {
                let cell = |i: usize| row.cells.get(idx[i]);
                let num = |i: usize| cell(i).and_then(Cell::number);
                let text = |i: usize| cell(i).and_then(Cell::text).map(str::to_owned);
                let ticker = text(0).unwrap_or_else(|| {
                    row.symbol
                        .split_once(':')
                        .map_or(row.symbol.clone(), |(_, t)| t.to_owned())
                });
                ScanQuote {
                    symbol: row.symbol.clone(),
                    ticker,
                    name: text(1),
                    close: num(2),
                    change_pct: num(3),
                    volume: num(4),
                    traded_value: num(5),
                    market_cap: num(6),
                    float_shares: num(7),
                    total_shares: num(8),
                    currency: text(9),
                    sector: text(10),
                    industry: text(11),
                    delay_minutes: cell(12).and_then(Cell::text).and_then(delay_of_update_mode),
                    perf_w: num(13),
                    perf_1m: num(14),
                    perf_ytd: num(15),
                    rel_volume: num(16),
                    kind: text(17),
                    known_at: self.captured_at,
                }
            })
            .collect();
        Ok(out)
    }
}

/// TradingView stock-screener connector (personal use only).
pub struct TradingViewScanner {
    gateway: Arc<HttpGateway>,
    config: TradingViewConfig,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for TradingViewScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TradingViewScanner")
            .field("base_url", &self.config.base_url)
            .finish_non_exhaustive()
    }
}

impl TradingViewScanner {
    /// A connector over `gateway` (the provider's registry gateway in production).
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, config: TradingViewConfig) -> Self {
        Self {
            gateway,
            config,
            clock: system_clock(),
        }
    }

    /// Replaces the wall clock (deterministic tests).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Runs one scan. The POST is idempotent (a read), so the gateway may retry it.
    ///
    /// # Errors
    /// [`ProviderError::InvalidConfig`] for a bad request, the gateway's errors
    /// (`OptInRequired` when personal use is off), or [`ProviderError::Parse`].
    pub async fn scan(&self, req: &ScanRequest) -> Result<ScanResult, ProviderError> {
        let body = req.body()?;
        let url = format!(
            "{}/{}/scan",
            self.config.base_url.trim_end_matches('/'),
            req.market
        );
        let request = GatewayRequest::new(PROVIDER, &url)?
            .with_user_agent(&self.config.user_agent)?
            .with_json_body(body)
            .with_idempotent(true);
        let resp = self.gateway.post(&request).await?;
        parse_scan(&resp.body, &req.columns, self.clock.now())
    }

    /// Runs a scan with [`QUOTE_COLUMNS`] and reads the rows as quotes.
    ///
    /// # Errors
    /// As [`Self::scan`] and [`ScanResult::quotes`].
    pub async fn scan_quotes(
        &self,
        mut req: ScanRequest,
    ) -> Result<(u64, Vec<ScanQuote>), ProviderError> {
        req.columns = QUOTE_COLUMNS.to_vec();
        let result = self.scan(&req).await?;
        Ok((result.total, result.quotes()?))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn req() -> ScanRequest {
        ScanRequest {
            market: "america",
            markets: None,
            columns: vec!["name", "close"],
            filters: vec![ScanFilter::at_least("market_cap_basic", 2e9)],
            sort: Some(("Value.Traded", true)),
            limit: 10,
            usd: true,
            symbols: Some(ScanSymbols::SymbolSet("SYML:SP;SPX".into())),
        }
    }

    #[test]
    fn body_matches_the_scanner_shape() {
        let body = String::from_utf8(req().body().unwrap()).unwrap();
        for part in [
            r#""columns":["name","close"]"#,
            r#""filter":[{"left":"market_cap_basic","operation":"egreater","right":2000000000.0}]"#,
            r#""range":[0,10]"#,
            r#""markets":["america"]"#,
            r#""sort":{"sortBy":"Value.Traded","sortOrder":"desc"}"#,
            r#""price_conversion":{"to_currency":"usd"}"#,
            r#""symbols":{"symbolset":["SYML:SP;SPX"]}"#,
        ] {
            assert!(body.contains(part), "{part} missing in {body}");
        }
        let mut global = req();
        global.market = "global";
        global.markets = Some(vec![]);
        global.usd = false;
        global.symbols = Some(ScanSymbols::Tickers(vec!["SP:SPX".into()]));
        let body = String::from_utf8(global.body().unwrap()).unwrap();
        assert!(!body.contains("markets") && !body.contains("price_conversion"));
        assert!(body.contains(r#""tickers":["SP:SPX"]"#));
    }

    #[test]
    fn body_refuses_bad_requests() {
        let mut bad = req();
        bad.market = "mars";
        assert!(bad.body().is_err());
        let mut bad = req();
        bad.limit = 0;
        assert!(bad.body().is_err());
        let mut bad = req();
        bad.symbols = Some(ScanSymbols::Tickers(vec!["AAPL\"}".into()]));
        assert!(bad.body().is_err());
    }

    #[test]
    fn parse_reads_rows_and_detects_drift() {
        let at: Timestamp = "2026-12-08T18:00:00Z".parse().unwrap();
        let ok = br#"{"totalCount":2,"data":[{"s":"NASDAQ:AAA","d":["AAA",10.5]},{"s":"NYSE:BBB","d":["BBB",null]}]}"#;
        let res = parse_scan(ok, &["name", "close"], at).unwrap();
        assert_eq!(res.total, 2);
        assert_eq!(res.rows[0].cells[1].number(), Some(10.5));
        assert_eq!(res.rows[1].cells[1].number(), None);
        assert!(!res.all_null("close"));
        for bad in [
            &br#"{"totalCount":1}"#[..],
            &br#"{"data":[{"s":"X:Y","d":["Y"]}]}"#[..],
            &br#"{"data":[{"d":["Y",1]}]}"#[..],
            &b"<html>"[..],
        ] {
            assert!(parse_scan(bad, &["name", "close"], at).is_err());
        }
    }

    #[test]
    fn update_mode_maps_to_a_delay() {
        assert_eq!(delay_of_update_mode("delayed_streaming_900"), Some(15));
        assert_eq!(delay_of_update_mode("streaming"), Some(0));
        assert_eq!(delay_of_update_mode("endofday"), None);
    }
}
