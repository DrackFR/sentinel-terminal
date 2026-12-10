//! Unofficial Yahoo Finance connector (personal use only, owner decision 2026-12-09).
//!
//! Ported from PersonalBB's `yahoo.py`:
//! - **Personal-use compliance:** `provider.toml` declares `use_class = "personal_use"` and
//!   `commercial_redistribution_allowed = false`. `providers.toml` enforces
//!   `fetch_mode = "opt_in_download"` and `default_enabled = false`. Every outbound call
//!   passes through [`HttpGateway`] (SPEC-0028), so when the `personal_use` setting is off,
//!   [`crate::policy::FetchGate`] blocks all requests with [`ProviderError::OptInRequired`]
//!   and zero transport calls.
//! - **Endpoints:**
//!   - Daily OHLCV chart + splits/dividends: `/v8/finance/chart/{symbol}?period1=...&period2=...&interval=1d&events=div,splits&includeAdjustedClose=true`
//!   - Intraday OHLCV chart: `/v8/finance/chart/{symbol}?range=...&interval=...&includePrePost=false`
//!   - Latest quote: `/v8/finance/chart/{symbol}?range=5d&interval=1d`
//!   - Symbol search: `/v1/finance/search?q=...&quotesCount=...&newsCount=0&listsCount=0`
//!   - Cookie/crumb session: `https://fc.yahoo.com/` (`A3=` cookie on 404/200) + `/v1/test/getcrumb`
//!     (1h in-memory TTL, automatic refresh once on HTTP 401).
//! - **Price correctness (Rule D3):** Yahoo `close` is split-adjusted and `adjclose` is
//!   split+dividend adjusted. Daily fetches always request `period2 = today + 2d` so
//!   `events.splits` contains every split up to today, then reconstruct raw as-traded OHLCV
//!   (`price * cum_split_factor`, `volume / cum_split_factor`) and raw cash dividends before
//!   filtering to `[start, end]`. `adjclose` is never stored as raw price.
//! - **Point-in-time (Rule D3):** Yahoo publishes no announcement timestamp, so `known_at` is
//!   always capture time (`captured_at`), never earlier.
//! - **No secrets:** Uses anonymous cookies and browser-like `User-Agent` only.

pub mod news;
pub mod options;
pub mod parse;
pub mod session;
pub mod summary;
pub mod symbols;

use std::collections::HashMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, Figi, ProviderManifest, ProviderOutput,
    ProviderRequest,
};

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::manifest::parse_manifest;
use crate::official::clock::{system_clock, Clock};
use crate::official::common::{provider_id, resolve_figi};

pub use news::{parse_news, parse_trending, YahooNewsItem};
pub use options::{parse_option_chain, YahooOptionChain, YahooOptionContract, YahooOptionQuote};
pub use parse::{
    local_date, parse_chart_daily, parse_chart_intraday, parse_quote, parse_quote_batch,
    parse_search, DriftReport, PriceBasis, YahooBatchQuote, YahooChartOutput, YahooIntradayOutput,
    YahooMeta, YahooQuote, YahooSearchHit,
};
pub use session::{YahooSession, CRUMB_TTL_SECS, DEFAULT_COOKIE_URL};
pub use summary::{
    parse_dividend_events, parse_split_events, parse_summary, YahooSummary, SUMMARY_MODULES,
};
pub use symbols::{
    encode_path_segment, escape_alias, exchange_suffix, to_yahoo_symbol, unescape_alias,
    validate_yahoo_symbol,
};

const PROVIDER: &str = "yahoo";

/// Embedded declarative `provider.toml` manifest for Yahoo Finance.
pub const YAHOO_TOML: &str = include_str!("provider.toml");

/// Default Yahoo Finance query API root.
pub const DEFAULT_BASE_URL: &str = "https://query1.finance.yahoo.com";

/// Browser-like `User-Agent` required by Yahoo Finance endpoints (PersonalBB `yahoo.py`).
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/// Supported Yahoo intraday bar intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YahooIntradayInterval {
    Min1,
    Min2,
    Min5,
    Min15,
    Min30,
    Hour1,
    Min90,
}

impl YahooIntradayInterval {
    /// Wire `interval` query parameter.
    #[must_use]
    pub const fn as_param(self) -> &'static str {
        match self {
            Self::Min1 => "1m",
            Self::Min2 => "2m",
            Self::Min5 => "5m",
            Self::Min15 => "15m",
            Self::Min30 => "30m",
            Self::Hour1 => "60m",
            Self::Min90 => "90m",
        }
    }

    /// Maximum lookback in days Yahoo serves for this interval (PersonalBB `_INTRADAY_MAX_DAYS`).
    #[must_use]
    pub const fn max_days(self) -> u32 {
        match self {
            Self::Min1 => 7,
            Self::Min2 | Self::Min5 | Self::Min15 | Self::Min30 | Self::Min90 => 60,
            Self::Hour1 => 730,
        }
    }
}

/// Supported Yahoo intraday lookback ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YahooIntradayRange {
    Day1,
    Day5,
    Month1,
    Month3,
}

impl YahooIntradayRange {
    /// Wire `range` query parameter.
    #[must_use]
    pub const fn as_param(self) -> &'static str {
        match self {
            Self::Day1 => "1d",
            Self::Day5 => "5d",
            Self::Month1 => "1mo",
            Self::Month3 => "3mo",
        }
    }

    /// Approximate span in days (used to validate against [`YahooIntradayInterval::max_days`]).
    #[must_use]
    pub const fn days(self) -> u32 {
        match self {
            Self::Day1 => 1,
            Self::Day5 => 5,
            Self::Month1 => 31,
            Self::Month3 => 92,
        }
    }
}

/// Lookback of a daily index chart ([`Yahoo::fetch_daily_chart`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YahooDailyRange {
    Year1,
    Year2,
}

impl YahooDailyRange {
    /// Wire `range` query parameter.
    #[must_use]
    pub const fn as_param(self) -> &'static str {
        match self {
            Self::Year1 => "1y",
            Self::Year2 => "2y",
        }
    }
}

/// Range and bar interval of a mini chart ([`Yahoo::fetch_chart`], the `GRID` monitor's
/// `Auto` mapping: 1D→5m, 5D→15m, 1M→1h, 3M/6M/YTD/1Y→1d, 5Y→1wk).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YahooChartSpan {
    Day1,
    Day5,
    Month1,
    Month3,
    Month6,
    Ytd,
    Year1,
    Year5,
}

impl YahooChartSpan {
    /// Wire `(range, interval)` query parameters.
    #[must_use]
    pub const fn params(self) -> (&'static str, &'static str) {
        match self {
            Self::Day1 => ("1d", "5m"),
            Self::Day5 => ("5d", "15m"),
            Self::Month1 => ("1mo", "60m"),
            Self::Month3 => ("3mo", "1d"),
            Self::Month6 => ("6mo", "1d"),
            Self::Ytd => ("ytd", "1d"),
            Self::Year1 => ("1y", "1d"),
            Self::Year5 => ("5y", "1wk"),
        }
    }
}

/// Most symbols one `/v7/finance/quote` request carries.
pub const MAX_QUOTE_BATCH: usize = 50;

/// Yahoo connector configuration (no credentials).
#[derive(Debug, Clone)]
pub struct YahooConfig {
    /// Chart / search / crumb API root (default [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// Cookie bootstrap URL (default [`DEFAULT_COOKIE_URL`]).
    pub cookie_url: String,
    /// `User-Agent` header sent to Yahoo endpoints.
    pub user_agent: String,
}

impl Default for YahooConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            cookie_url: DEFAULT_COOKIE_URL.to_owned(),
            user_agent: BROWSER_USER_AGENT.to_owned(),
        }
    }
}

/// Vendor-native daily chart query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YahooQuery {
    pub figi: Figi,
    pub symbol: String,
    pub start: Option<Date>,
    pub end: Option<Date>,
    pub as_of: Timestamp,
}

/// Raw HTTP payload captured from Yahoo.
#[derive(Debug, Clone)]
pub struct YahooPayload {
    pub body: Vec<u8>,
    pub query: YahooQuery,
    pub captured_at: Timestamp,
}

/// Yahoo Finance connector (personal use only).
pub struct Yahoo {
    manifest: ProviderManifest,
    gateway: Arc<HttpGateway>,
    config: YahooConfig,
    symbols: HashMap<Figi, String>,
    clock: Arc<dyn Clock>,
    sessions: session::SessionManager,
}

impl Yahoo {
    /// Creates a new Yahoo connector over `gateway` with a `{Figi -> yahoo_symbol}` map.
    pub fn new(
        gateway: Arc<HttpGateway>,
        config: YahooConfig,
        symbols: HashMap<Figi, String>,
    ) -> Result<Self, ProviderError> {
        let manifest = parse_manifest(YAHOO_TOML)?;
        for sym in symbols.values() {
            validate_yahoo_symbol(sym)?;
        }
        let sessions = session::SessionManager::new(
            config.cookie_url.clone(),
            &config.base_url,
            config.user_agent.clone(),
        );
        Ok(Self {
            manifest,
            gateway,
            config,
            symbols,
            clock: system_clock(),
            sessions,
        })
    }

    /// Replaces the wall clock (deterministic tests).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Builds a validated `GatewayRequest` for `path` with Yahoo's browser `User-Agent`.
    fn build_request(&self, path: &str) -> Result<GatewayRequest, ProviderError> {
        let url = format!("{}{path}", self.config.base_url.trim_end_matches('/'));
        GatewayRequest::new(PROVIDER, &url)?.with_user_agent(&self.config.user_agent)
    }

    /// Executes a GET request; if Yahoo answers HTTP 401 (crumb required / expired), acquires
    /// or refreshes the anonymous cookie+crumb session and retries once with `crumb` + `Cookie`.
    async fn get_with_crumb_fallback(
        &self,
        req: &GatewayRequest,
    ) -> Result<crate::http::RawResponse, ProviderError> {
        match self.gateway.get(req).await {
            Ok(resp) => Ok(resp),
            Err(ProviderError::Status { status: 401, .. }) => self.get_with_crumb(req).await,
            Err(err) => Err(err),
        }
    }

    /// Executes a GET request with an anonymous cookie+crumb session; on HTTP 401, forces
    /// one session refresh and retries once (matching PersonalBB `quote_summary` / `v7/quote`).
    pub async fn get_with_crumb(
        &self,
        base_req: &GatewayRequest,
    ) -> Result<crate::http::RawResponse, ProviderError> {
        for attempt in 0..2 {
            let sess = self
                .sessions
                .get_or_refresh(&self.gateway, &self.clock, attempt > 0)
                .await?;
            let authed = base_req
                .clone()
                .with_query("crumb", sess.crumb.clone())
                .with_auth(Auth::Header {
                    name: "Cookie",
                    value: SecretString::new(sess.cookie.expose()),
                });
            match self.gateway.get(&authed).await {
                Ok(resp) => return Ok(resp),
                Err(ProviderError::Status { status: 401, .. }) if attempt == 0 => {
                    self.sessions.invalidate().await;
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(ProviderError::Status {
            status: 401,
            host: base_req.host(),
        })
    }

    /// Fetches daily OHLCV bars + dividends + splits for `query`, requesting through
    /// `today + 2d` so every split up to today is present for exact raw-price unadjustment.
    pub async fn fetch_daily_raw(&self, query: &YahooQuery) -> Result<YahooPayload, ProviderError> {
        let now = self.clock.now();
        let today = now.to_zoned_datetime(TimeZone::UTC).date();
        let floor_date = query.start.map_or_else(
            || {
                today
                    .checked_sub(5.years())
                    .unwrap_or(Date::constant(2000, 1, 1))
            },
            |s| Date::new(s.year(), 1, 1).unwrap_or(s),
        );
        let period1 = floor_date
            .to_zoned_datetime(TimeZone::UTC)
            .map_err(|_| ProviderError::InvalidConfig("start date out of range".into()))?
            .timestamp()
            .as_second();
        let period2 = today
            .checked_add(2.days())
            .unwrap_or(today)
            .to_zoned_datetime(TimeZone::UTC)
            .map_err(|_| ProviderError::InvalidConfig("end date out of range".into()))?
            .timestamp()
            .as_second();

        let seg = encode_path_segment(&query.symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("period1", period1.to_string())
            .with_query("period2", period2.to_string())
            .with_query("interval", "1d")
            .with_query("events", "div,splits")
            .with_query("includeAdjustedClose", "true");
        let resp = self.get_with_crumb_fallback(&req).await?;
        Ok(YahooPayload {
            body: resp.body,
            query: query.clone(),
            captured_at: self.clock.now(),
        })
    }

    /// Parses a daily payload and verifies canonical identity via `resolver` (Rule D1).
    pub fn parse_daily(
        &self,
        raw: &YahooPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<YahooChartOutput, ProviderError> {
        let pid = provider_id(PROVIDER)?;
        // D1: the vendor symbol must resolve deterministically to the query's FIGI.
        let resolved_figi = resolve_figi(resolver, &pid, &raw.query.symbol)?
            .filter(|figi| *figi == raw.query.figi)
            .ok_or_else(|| ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: raw.query.symbol.clone(),
            })?;
        parse_chart_daily(
            &raw.body,
            &raw.query.symbol,
            resolved_figi,
            raw.query.start,
            raw.query.end,
            raw.query.as_of,
            raw.captured_at,
            pid,
        )
    }

    /// Fetches intraday bars for `symbol` (`includePrePost=false`, regular session only).
    pub async fn fetch_intraday(
        &self,
        symbol: &str,
        interval: YahooIntradayInterval,
        range: YahooIntradayRange,
    ) -> Result<YahooIntradayOutput, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        if range.days() > interval.max_days() {
            return Err(ProviderError::InvalidConfig(format!(
                "yahoo keeps {} bars for at most {} days (requested {})",
                interval.as_param(),
                interval.max_days(),
                range.as_param()
            )));
        }
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("range", range.as_param())
            .with_query("interval", interval.as_param())
            .with_query("includePrePost", "false");
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_chart_intraday(&resp.body, symbol, self.clock.now())
    }

    /// Fetches the latest quote for `symbol` from a 5-day chart (`range=5d`).
    pub async fn fetch_quote(&self, symbol: &str) -> Result<YahooQuote, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("range", "5d")
            .with_query("interval", "1d")
            .with_query("events", "div,splits")
            .with_query("includeAdjustedClose", "true");
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_quote(&resp.body, symbol, self.clock.now())
    }

    /// Latest quotes of up to [`MAX_QUOTE_BATCH`] symbols in **one** request
    /// (`/v7/finance/quote?symbols=a,b,c`, cookie + crumb session). Unknown symbols are
    /// simply absent from the result.
    pub async fn fetch_quote_batch(
        &self,
        symbols: &[&str],
    ) -> Result<Vec<YahooBatchQuote>, ProviderError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }
        if symbols.len() > MAX_QUOTE_BATCH {
            return Err(ProviderError::InvalidConfig(format!(
                "yahoo quote batch holds at most {MAX_QUOTE_BATCH} symbols"
            )));
        }
        for symbol in symbols {
            validate_yahoo_symbol(symbol)?;
        }
        let req = self
            .build_request("/v7/finance/quote")?
            .with_query("symbols", symbols.join(","));
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_quote_batch(&resp.body, self.clock.now())
    }

    /// The listed expiries, quote and contracts of one expiry of `symbol`
    /// (`/v7/finance/options/{symbol}[?date=expiry]`, cookie + crumb session). `expiry`
    /// `None` asks for the nearest expiry. Display references only (never stored).
    pub async fn fetch_options(
        &self,
        symbol: &str,
        expiry: Option<i64>,
    ) -> Result<YahooOptionChain, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let seg = encode_path_segment(symbol);
        let mut req = self.build_request(&format!("/v7/finance/options/{seg}"))?;
        if let Some(e) = expiry {
            req = req.with_query("date", e.to_string());
        }
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_option_chain(&resp.body, self.clock.now())
    }

    /// Bars of a mini chart over `span` (regular session only). Display references: never
    /// stored as raw OHLCV (raw daily bars go through [`Self::fetch_daily_raw`]).
    pub async fn fetch_chart(
        &self,
        symbol: &str,
        span: YahooChartSpan,
    ) -> Result<YahooIntradayOutput, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let (range, interval) = span.params();
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("range", range)
            .with_query("interval", interval)
            .with_query("includePrePost", "false");
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_chart_intraday(&resp.body, symbol, self.clock.now())
    }

    /// Daily closes of an instrument without corporate actions (an index) over `range`
    /// (`interval=1d`). The bars are display references (YTD, 1M, 1Y bases); they are never
    /// stored as raw OHLCV, which goes through [`Self::fetch_daily_raw`].
    pub async fn fetch_daily_chart(
        &self,
        symbol: &str,
        range: YahooDailyRange,
    ) -> Result<YahooIntradayOutput, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("range", range.as_param())
            .with_query("interval", "1d")
            .with_query("includePrePost", "false");
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_chart_intraday(&resp.body, symbol, self.clock.now())
    }

    /// Every [`SUMMARY_MODULES`] module of `symbol` in **one** `/v10/finance/quoteSummary`
    /// request (cookie + crumb session, refreshed once on HTTP 401). Display references
    /// for the security-scoped views (`ANR`, `EE`, `ERN`, `DVD`, `HDS`, `SI`).
    ///
    /// # Errors
    /// The gateway's errors (`OptInRequired` while personal use is off), HTTP 404 when the
    /// source has no data for the symbol, or a parse error.
    pub async fn fetch_summary(&self, symbol: &str) -> Result<YahooSummary, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v10/finance/quoteSummary/{seg}"))?
            .with_query("modules", SUMMARY_MODULES.join(","));
        let resp = self.get_with_crumb(&req).await?;
        parse_summary(&resp.body)
    }

    /// Every cash dividend of `symbol` on record (`range=max`, monthly bars, `events=div,splits`),
    /// as traded (split-unadjusted), and every share split, both oldest first.
    ///
    /// # Errors
    /// The gateway's errors or a parse error.
    pub async fn fetch_dividends(
        &self,
        symbol: &str,
    ) -> Result<
        (
            Vec<sentinel_core::equity::DividendDto>,
            Vec<sentinel_core::equity::SplitDto>,
        ),
        ProviderError,
    > {
        validate_yahoo_symbol(symbol)?;
        let seg = encode_path_segment(symbol);
        let req = self
            .build_request(&format!("/v8/finance/chart/{seg}"))?
            .with_query("range", "max")
            .with_query("interval", "1mo")
            .with_query("events", "div,splits");
        let resp = self.get_with_crumb_fallback(&req).await?;
        Ok((
            parse_dividend_events(&resp.body)?,
            parse_split_events(&resp.body)?,
        ))
    }

    /// Latest stories about `symbol` (`/v1/finance/search?newsCount=`), newest first.
    /// Display references for `N` (personal use, never stored).
    ///
    /// # Errors
    /// The gateway's errors (`OptInRequired` while personal use is off) or a parse error.
    pub async fn fetch_news(
        &self,
        symbol: &str,
        count: u32,
    ) -> Result<Vec<YahooNewsItem>, ProviderError> {
        validate_yahoo_symbol(symbol)?;
        let req = self
            .build_request("/v1/finance/search")?
            .with_query("q", symbol)
            .with_query("quotesCount", "0")
            .with_query("newsCount", count.clamp(1, 50).to_string())
            .with_query("listsCount", "0");
        let resp = self.get_with_crumb_fallback(&req).await?;
        let mut items = parse_news(&resp.body)?;
        items.sort_by_key(|i| std::cmp::Reverse(i.published_at));
        Ok(items)
    }

    /// Trending tickers of a region (`/v1/finance/trending/{region}`), most trending
    /// first. Display references for `TREND` (personal use, never stored).
    ///
    /// # Errors
    /// The gateway's errors or a parse error.
    pub async fn fetch_trending(
        &self,
        region: &str,
        count: u32,
    ) -> Result<Vec<String>, ProviderError> {
        if region.len() != 2 || !region.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(ProviderError::Unsupported("yahoo: bad region".into()));
        }
        let req = self
            .build_request(&format!("/v1/finance/trending/{region}"))?
            .with_query("count", count.clamp(1, 50).to_string());
        let resp = self.get_with_crumb_fallback(&req).await?;
        parse_trending(&resp.body)
    }

    /// Searches symbols on `/v1/finance/search`.
    ///
    /// Preserves [`ProviderError::OptInRequired`] (never silently swallows an opt-in block);
    /// degrades other upstream / parse errors to an empty list, matching PersonalBB `yahoo.search`.
    pub async fn search(
        &self,
        term: &str,
        limit: usize,
    ) -> Result<Vec<YahooSearchHit>, ProviderError> {
        let trimmed = term.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let req = self
            .build_request("/v1/finance/search")?
            .with_query("q", trimmed)
            .with_query("quotesCount", limit.to_string())
            .with_query("newsCount", "0")
            .with_query("listsCount", "0");
        match self.get_with_crumb_fallback(&req).await {
            Ok(resp) => Ok(parse_search(&resp.body).unwrap_or_default()),
            Err(err @ ProviderError::OptInRequired { .. }) => Err(err),
            Err(_) => Ok(Vec::new()),
        }
    }
}

impl DataProvider for Yahoo {
    type VendorQuery = YahooQuery;
    type RawPayload = YahooPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let figi = match &req.topic {
            DataHubTopic::MarketQuote(figi) => figi.clone(),
            other => {
                return Err(CoreError::Provider(format!(
                    "yahoo handles market:quote topics only, got {other}"
                )));
            }
        };
        let symbol = self
            .symbols
            .get(&figi)
            .ok_or_else(|| {
                CoreError::Provider(format!("no yahoo symbol registered for FIGI {figi}"))
            })?
            .clone();
        Ok(YahooQuery {
            figi,
            symbol,
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        self.fetch_daily_raw(query)
            .await
            .map_err(|e| CoreError::Provider(e.to_string()))
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let out = self
            .parse_daily(&raw, resolver)
            .map_err(|e| CoreError::Provider(e.to_string()))?;
        Ok(ProviderOutput::OhlcvBars {
            figi: out.figi,
            bars: out.bars,
        })
    }
}
