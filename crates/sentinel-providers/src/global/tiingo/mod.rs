//! Tiingo connector (`api.tiingo.com`, SPEC-0010 §4.2): 30+ year US EOD history and
//! IEX real-time top-of-book / last-sale quotes, BYOK.
//!
//! * **Strict non-commercial BYOK compliance:** `provider.toml` declares
//!   `byok_required = true` and `commercial_redistribution_allowed = false`.
//! * **Raw vs adjusted (Rule D3):** `/tiingo/daily/{ticker}/prices` reads ONLY raw
//!   unadjusted `open/high/low/close/volume` into [`RawOhlcvBar`]. Tiingo's `adjOpen`,
//!   `adjHigh`, `adjLow`, `adjClose`, and `adjVolume` fields are deliberately unmodeled
//!   so adjusted series can never become the stored price series.
//! * **Corporate actions (Rule D3):** `divCash` (`CorporateActionKind::Dividend`) and
//!   `splitFactor` (`Split` when `> 1.0`, `ReverseSplit` when `0.0 < factor < 1.0`) are
//!   extracted into separate [`CorporateActionEvent`] records. Because Tiingo EOD rows
//!   carry no announcement date, `known_at` is stamped with the first-capture instant of
//!   the injectable [`Clock`] (never the caller's `as_of_date`), and events with
//!   `known_at > as_of_date` are excluded (zero look-ahead).
//! * **IEX freshness (Rule D5):** `/iex/{ticker}` maps to [`QuoteSnapshot`] tagged with
//!   [`FreshnessBadge::Live`] (`A`) during US regular market hours (`09:30`–`16:00`
//!   `America/New_York`) for active quotes, and [`FreshnessBadge::DelayedEod`] (`*`)
//!   outside market hours or when no active session quote is present.
//! * **Starter-tier quota guard:** enforces `50 req/hour`, `1,000 req/day`, and
//!   `500 unique symbols/month` keyed to UTC via the injectable [`Clock`], returning
//!   [`ProviderError::BudgetExhausted`] before dispatch when exceeded.
//! * **Rule D1:** vendor tickers are verified through [`EntityResolver`] (trusted
//!   mappings only); FIGIs are never invented here.
//! * **Rule S5:** the BYOK token is wrapped in [`SecretString`] and sent strictly as
//!   `Authorization: Token <secret>` via [`HttpGateway`]; it never enters URLs, `Debug`
//!   output, errors, or `tracing` logs.

mod market_hours;
mod quota;

use std::collections::HashMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, CorporateActionEvent, CorporateActionKind, CurrencyCode, DataHubTopic, DataProvider,
    EntityResolver, Figi, FreshnessBadge, ProviderId, ProviderManifest, ProviderOutput,
    ProviderRequest, QuoteSnapshot, RawOhlcvBar,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, RequestBudget, SecretString};
use crate::manifest::parse_manifest;
use crate::official::clock::{system_clock, Clock};
use crate::official::common::{
    date_to_ns, parse_iso_date, provider_id, resolve_figi, NANOS_PER_DAY,
};

pub use market_hours::is_us_regular_market_hours;
pub use quota::{
    TiingoQuotaLimits, TiingoQuotaUsage, STARTER_DAILY_LIMIT, STARTER_HOURLY_LIMIT,
    STARTER_MONTHLY_UNIQUE_SYMBOLS,
};

use market_hours::classify_iex_freshness;
use quota::{SymbolBudgetCharge, TiingoQuota};

const PROVIDER: &str = "tiingo";

/// Embedded declarative `provider.toml` manifest for Tiingo.
pub const TIINGO_TOML: &str = include_str!("provider.toml");

/// Default Tiingo REST API root.
pub const DEFAULT_BASE_URL: &str = "https://api.tiingo.com";

/// Tiingo REST endpoint served by [`Tiingo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiingoEndpoint {
    /// 30+ year US EOD history (`/tiingo/daily/{ticker}/prices`).
    DailyEod,
    /// IEX real-time top-of-book / last-sale quote (`/iex/{ticker}`).
    IexQuote,
}

/// Connector configuration.
#[derive(Debug, Clone)]
pub struct TiingoConfig {
    /// API root (default [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// Default endpoint used by the [`DataProvider`] trait methods.
    pub endpoint: TiingoEndpoint,
    /// Starter-tier quota limits (hourly requests, daily requests, monthly unique symbols).
    pub quota: TiingoQuotaLimits,
}

impl Default for TiingoConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            endpoint: TiingoEndpoint::DailyEod,
            quota: TiingoQuotaLimits::default(),
        }
    }
}

/// Vendor-native Tiingo query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiingoQuery {
    /// Canonical instrument.
    pub figi: Figi,
    /// Vendor ticker symbol (e.g. `AAPL`).
    pub symbol: String,
    /// Target endpoint.
    pub endpoint: TiingoEndpoint,
    /// Inclusive first day to keep (EOD only).
    pub start: Option<Date>,
    /// Inclusive last day to keep (EOD only).
    pub end: Option<Date>,
    /// Knowledge cutoff (no look-ahead).
    pub as_of: Timestamp,
}

/// Raw HTTP payload captured from Tiingo.
#[derive(Debug, Clone)]
pub struct TiingoPayload {
    /// Raw JSON body.
    pub body: Vec<u8>,
    /// Originating query.
    pub query: TiingoQuery,
    /// First-capture instant from the injectable [`Clock`].
    pub captured_at: Timestamp,
}

/// Transformed Tiingo EOD answer: raw unadjusted bars and corporate actions kept apart (Rule D3).
#[derive(Debug, Clone)]
pub struct TiingoEodOutput {
    /// Canonical instrument.
    pub figi: Figi,
    /// Raw unadjusted OHLCV bars (`adj*` fields are never read).
    pub bars: Vec<RawOhlcvBar>,
    /// Separate dividend and split / reverse-split corporate action events.
    pub corporate_actions: Vec<CorporateActionEvent>,
    /// Freshness badge (always [`FreshnessBadge::DelayedEod`], `*`).
    pub freshness: FreshnessBadge,
}

/// Transformed Tiingo IEX quote paired with its Rule D5 freshness badge.
#[derive(Debug, Clone, PartialEq)]
pub struct TiingoQuoteOutput {
    /// Canonical top-of-book / last-trade snapshot.
    pub quote: QuoteSnapshot,
    /// Freshness badge (`A` during US market hours with active quote, `*` outside hours).
    pub freshness: FreshnessBadge,
}

// `adjOpen`, `adjHigh`, `adjLow`, `adjClose`, and `adjVolume` are deliberately not
// modeled so adjusted prices can never leak into stored `RawOhlcvBar`s (Rule D3).
#[derive(Deserialize)]
struct EodRow {
    date: String,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    #[serde(default, rename = "divCash")]
    div_cash: Option<f64>,
    #[serde(default, rename = "splitFactor")]
    split_factor: Option<f64>,
}

#[derive(Deserialize)]
struct IexRow {
    ticker: String,
    timestamp: Option<String>,
    #[serde(default, rename = "quoteTimestamp")]
    quote_timestamp: Option<String>,
    #[serde(default, rename = "lastSaleTimestamp")]
    last_sale_timestamp: Option<String>,
    last: Option<f64>,
    #[serde(default, rename = "tngoLast")]
    tngo_last: Option<f64>,
    #[serde(default, rename = "prevClose")]
    prev_close: Option<f64>,
    #[serde(default, rename = "bidPrice")]
    bid_price: Option<f64>,
    #[serde(default, rename = "bidSize")]
    bid_size: Option<f64>,
    #[serde(default, rename = "askPrice")]
    ask_price: Option<f64>,
    #[serde(default, rename = "askSize")]
    ask_size: Option<f64>,
    volume: Option<f64>,
}

/// Overlap window in calendar days applied on incremental EOD refetches so late-arriving
/// dividend, split, or bar revisions in the trailing week are always re-captured.
pub const INCREMENTAL_REFETCH_OVERLAP_DAYS: i64 = 7;

/// Computes the inclusive `startDate` for an incremental Tiingo EOD refetch by backing up
/// [`INCREMENTAL_REFETCH_OVERLAP_DAYS`] (7 calendar days) from `last_stored_date`.
pub fn incremental_start_date(last_stored_date: Date) -> Result<Date, ProviderError> {
    last_stored_date
        .checked_sub(jiff::Span::new().days(INCREMENTAL_REFETCH_OVERLAP_DAYS))
        .map_err(|e| ProviderError::Unsupported(format!("incremental start date underflow: {e}")))
}

fn json_error(what: &str, e: &sonic_rs::Error) -> ProviderError {
    ProviderError::parse(
        PROVIDER,
        format!(
            "{what}: {:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ),
    )
}

/// Validates a vendor ticker placed into a Tiingo URL path segment.
fn validate_symbol(symbol: &str) -> Result<(), ProviderError> {
    let ok = !symbol.is_empty()
        && symbol.len() <= 32
        && symbol != "."
        && symbol != ".."
        && !symbol.contains("..")
        && !symbol.starts_with('.')
        && !symbol.ends_with('.')
        && symbol
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%'));
    if !ok {
        return Err(ProviderError::InvalidConfig(
            "invalid tiingo symbol in symbol map".into(),
        ));
    }
    Ok(())
}

/// Validates the BYOK token without ever echoing it in errors (Rule S5).
fn build_auth_header(token: &SecretString) -> Result<SecretString, ProviderError> {
    let raw = token.expose();
    if raw.trim().is_empty() {
        return Err(ProviderError::InvalidConfig("tiingo token is empty".into()));
    }
    if !raw.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(ProviderError::InvalidConfig(
            "tiingo token contains invalid header characters".into(),
        ));
    }
    Ok(SecretString::new(format!("Token {raw}")))
}

fn parse_rfc3339_ts(s: &str) -> Result<Timestamp, ProviderError> {
    s.parse::<Timestamp>()
        .map_err(|_| ProviderError::parse(PROVIDER, "bad RFC3339 timestamp"))
}

/// Tiingo market data provider (30Y US EOD + IEX real-time quotes).
#[derive(Debug, Clone)]
pub struct Tiingo {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    auth_header: SecretString,
    config: TiingoConfig,
    symbols: HashMap<Figi, String>,
    clock: Arc<dyn Clock>,
    quota: Arc<TiingoQuota>,
}

impl Tiingo {
    /// Creates a Tiingo connector with the embedded `provider.toml` manifest.
    ///
    /// `symbols` maps canonical [`Figi`] identifiers to Tiingo ticker symbols (supplied
    /// by the canonical identity graph; never invented here).
    pub fn new(
        gateway: Arc<HttpGateway>,
        token: SecretString,
        config: TiingoConfig,
        symbols: HashMap<Figi, String>,
    ) -> Result<Self, ProviderError> {
        let auth_header = build_auth_header(&token)?;
        for sym in symbols.values() {
            validate_symbol(sym)?;
        }
        let clock = system_clock();
        let quota = Arc::new(TiingoQuota::new(config.quota, Arc::clone(&clock)));
        Ok(Self {
            manifest: parse_manifest(TIINGO_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            auth_header,
            config,
            symbols,
            clock,
            quota,
        })
    }

    /// Replaces the clock used for first-capture stamping, US market-hours freshness
    /// classification, and UTC quota window rollovers. Resets the quota state.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.quota = Arc::new(TiingoQuota::new(self.config.quota, Arc::clone(&clock)));
        self.clock = clock;
        self
    }

    /// Returns the current Starter-tier quota consumption for the active UTC hour,
    /// UTC day, and UTC calendar month.
    #[must_use]
    pub fn quota_usage(&self) -> TiingoQuotaUsage {
        self.quota.usage()
    }

    /// Runs the full TET cycle for 30+ year US EOD history and returns raw OHLCV bars
    /// separated from `divCash` / `splitFactor` corporate actions (Rule D3).
    pub async fn fetch_eod(
        &self,
        req: &ProviderRequest,
        resolver: &dyn EntityResolver,
    ) -> Result<TiingoEodOutput, CoreError> {
        let query = self.build_query(req, TiingoEndpoint::DailyEod)?;
        let raw = self.extract_raw(&query).await?;
        Ok(self.parse_eod(&raw, resolver)?)
    }

    /// Runs the full TET cycle for an incremental US EOD refetch starting
    /// [`INCREMENTAL_REFETCH_OVERLAP_DAYS`] (7 calendar days) before `last_stored_date`
    /// so trailing-week corporate actions or bar revisions are never missed.
    pub async fn fetch_eod_incremental(
        &self,
        figi: Figi,
        last_stored_date: Date,
        end: Option<Date>,
        as_of_date: Timestamp,
        resolver: &dyn EntityResolver,
    ) -> Result<TiingoEodOutput, CoreError> {
        let start = incremental_start_date(last_stored_date)?;
        let req = ProviderRequest {
            topic: DataHubTopic::MarketQuote(figi),
            as_of_date,
            start: Some(start),
            end,
        };
        self.fetch_eod(&req, resolver).await
    }

    /// Runs the full TET cycle for an IEX real-time quote and returns the canonical
    /// [`QuoteSnapshot`] paired with its Rule D5 [`FreshnessBadge`].
    pub async fn fetch_iex_quote(
        &self,
        req: &ProviderRequest,
        resolver: &dyn EntityResolver,
    ) -> Result<TiingoQuoteOutput, CoreError> {
        let query = self.build_query(req, TiingoEndpoint::IexQuote)?;
        let raw = self.extract_raw(&query).await?;
        Ok(self.parse_iex_quote(&raw, resolver)?)
    }

    /// Pure offline parser for `/tiingo/daily/{ticker}/prices` payloads.
    pub fn parse_eod(
        &self,
        raw: &TiingoPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<TiingoEodOutput, ProviderError> {
        let q = &raw.query;
        if q.endpoint != TiingoEndpoint::DailyEod {
            return Err(ProviderError::Unsupported(
                "parse_eod requires a DailyEod payload".into(),
            ));
        }
        self.verify_symbol(resolver, &q.symbol, &q.figi)?;

        let rows: Vec<EodRow> =
            sonic_rs::from_slice(&raw.body).map_err(|e| json_error("eod json", &e))?;

        let as_of_ns = q.as_of.as_nanosecond();
        let usd = CurrencyCode::parse("USD")?;
        let mut bars = Vec::with_capacity(rows.len());
        let mut corporate_actions = Vec::new();

        for row in &rows {
            let bar_date = parse_iso_date(PROVIDER, &row.date)?;
            let ts_ns = date_to_ns(bar_date)?;
            // An EOD bar is only knowable once its UTC day has ended (no look-ahead).
            let visible_ns = i128::from(ts_ns) + i128::from(NANOS_PER_DAY);
            if visible_ns > as_of_ns
                || q.start.is_some_and(|s| bar_date < s)
                || q.end.is_some_and(|e| bar_date > e)
            {
                continue;
            }

            if let (Some(open), Some(high), Some(low), Some(close)) =
                (row.open, row.high, row.low, row.close)
            {
                let volume = row.volume.unwrap_or(0.0);
                if open.is_finite()
                    && high.is_finite()
                    && low.is_finite()
                    && close.is_finite()
                    && volume.is_finite()
                {
                    bars.push(RawOhlcvBar {
                        timestamp_ns: ts_ns,
                        open,
                        high,
                        low,
                        close,
                        volume,
                    });
                }
            }

            // Corporate actions carry first-capture `known_at` and respect `as_of` (Rule D3).
            if raw.captured_at <= q.as_of {
                if let Some(div) = row.div_cash {
                    if div.is_finite() && div > 0.0 {
                        corporate_actions.push(CorporateActionEvent {
                            figi: q.figi.clone(),
                            kind: CorporateActionKind::Dividend,
                            ex_date: bar_date,
                            record_date: None,
                            pay_date: None,
                            known_at: raw.captured_at,
                            ratio_numerator: 1.0,
                            ratio_denominator: 1.0,
                            cash_amount: Some(div),
                            currency: usd.clone(),
                            source_provider: self.id.clone(),
                        });
                    }
                }
                if let Some(factor) = row.split_factor {
                    if factor.is_finite() && factor > 0.0 && (factor - 1.0).abs() > 1e-12 {
                        let kind = if factor > 1.0 {
                            CorporateActionKind::Split
                        } else {
                            CorporateActionKind::ReverseSplit
                        };
                        corporate_actions.push(CorporateActionEvent {
                            figi: q.figi.clone(),
                            kind,
                            ex_date: bar_date,
                            record_date: None,
                            pay_date: None,
                            known_at: raw.captured_at,
                            ratio_numerator: factor,
                            ratio_denominator: 1.0,
                            cash_amount: None,
                            currency: usd.clone(),
                            source_provider: self.id.clone(),
                        });
                    }
                }
            }
        }

        bars.sort_by_key(|b| b.timestamp_ns);
        corporate_actions.sort_by_key(|e| (e.ex_date, e.known_at));

        Ok(TiingoEodOutput {
            figi: q.figi.clone(),
            bars,
            corporate_actions,
            freshness: FreshnessBadge::DelayedEod,
        })
    }

    /// Pure offline parser for `/iex/{ticker}` payloads.
    pub fn parse_iex_quote(
        &self,
        raw: &TiingoPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<TiingoQuoteOutput, ProviderError> {
        let q = &raw.query;
        if q.endpoint != TiingoEndpoint::IexQuote {
            return Err(ProviderError::Unsupported(
                "parse_iex_quote requires an IexQuote payload".into(),
            ));
        }

        let rows: Vec<IexRow> =
            sonic_rs::from_slice(&raw.body).map_err(|e| json_error("iex json", &e))?;
        let row = rows
            .into_iter()
            .find(|r| r.ticker.eq_ignore_ascii_case(&q.symbol))
            .ok_or_else(|| {
                ProviderError::parse(PROVIDER, format!("no iex quote for `{}`", q.symbol))
            })?;

        // Rule D1: verify response ticker resolves to the requested canonical FIGI.
        self.verify_symbol(resolver, &row.ticker, &q.figi)?;

        let quote_ts = match (
            row.quote_timestamp
                .as_deref()
                .map(parse_rfc3339_ts)
                .transpose()?,
            row.last_sale_timestamp
                .as_deref()
                .map(parse_rfc3339_ts)
                .transpose()?,
        ) {
            (Some(qt), Some(ls)) => qt.max(ls),
            (Some(qt), None) => qt,
            (None, Some(ls)) => ls,
            (None, None) => {
                let ts_str = row
                    .timestamp
                    .as_deref()
                    .ok_or_else(|| ProviderError::parse(PROVIDER, "iex quote missing timestamp"))?;
                parse_rfc3339_ts(ts_str)?
            }
        };

        if quote_ts > q.as_of {
            return Err(ProviderError::parse(
                PROVIDER,
                "iex quote timestamp exceeds as_of_date",
            ));
        }
        let timestamp_ns = i64::try_from(quote_ts.as_nanosecond()).map_err(|_| {
            ProviderError::parse(PROVIDER, "iex quote timestamp overflows i64 nanoseconds")
        })?;

        let last = row
            .last
            .or(row.tngo_last)
            .or(row.prev_close)
            .filter(|v| v.is_finite())
            .ok_or_else(|| ProviderError::parse(PROVIDER, "iex quote missing finite last price"))?;

        let bid = row.bid_price.filter(|v| v.is_finite()).unwrap_or(0.0);
        let ask = row.ask_price.filter(|v| v.is_finite()).unwrap_or(0.0);
        let bid_size = row.bid_size.filter(|v| v.is_finite()).unwrap_or(0.0);
        let ask_size = row.ask_size.filter(|v| v.is_finite()).unwrap_or(0.0);
        let volume = row.volume.filter(|v| v.is_finite()).unwrap_or(0.0);

        let has_active_quote =
            row.last.is_some() || row.bid_price.is_some() || row.ask_price.is_some();
        let freshness = classify_iex_freshness(raw.captured_at, quote_ts, has_active_quote)?;

        Ok(TiingoQuoteOutput {
            quote: QuoteSnapshot {
                figi: q.figi.clone(),
                timestamp_ns,
                bid,
                ask,
                last,
                bid_size,
                ask_size,
                volume,
            },
            freshness,
        })
    }

    fn build_query(
        &self,
        req: &ProviderRequest,
        endpoint: TiingoEndpoint,
    ) -> Result<TiingoQuery, ProviderError> {
        let DataHubTopic::MarketQuote(figi) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "tiingo serves market:quote:<FIGI> only".into(),
            ));
        };
        let symbol = self.symbols.get(figi).ok_or_else(|| {
            ProviderError::Unsupported(format!("no Tiingo symbol registered for {figi}"))
        })?;
        Ok(TiingoQuery {
            figi: figi.clone(),
            symbol: symbol.clone(),
            endpoint,
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    fn verify_symbol(
        &self,
        resolver: &dyn EntityResolver,
        symbol: &str,
        expected: &Figi,
    ) -> Result<(), ProviderError> {
        let resolved =
            resolve_figi(resolver, &self.id, symbol)?.ok_or_else(|| ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: symbol.to_owned(),
            })?;
        if &resolved != expected {
            return Err(ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: symbol.to_owned(),
            });
        }
        Ok(())
    }
}

impl DataProvider for Tiingo {
    type VendorQuery = TiingoQuery;
    type RawPayload = TiingoPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        Ok(self.build_query(req, self.config.endpoint)?)
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let root = self.config.base_url.trim_end_matches('/');
        let mut request = match query.endpoint {
            TiingoEndpoint::DailyEod => {
                let url = format!("{root}/tiingo/daily/{}/prices", query.symbol);
                let mut r = GatewayRequest::new(PROVIDER, &url)?.with_query("format", "json");
                if let Some(start) = query.start {
                    r = r.with_query("startDate", start.to_string());
                }
                if let Some(end) = query.end {
                    r = r.with_query("endDate", end.to_string());
                }
                r
            }
            TiingoEndpoint::IexQuote => {
                let url = format!("{root}/iex/{}", query.symbol);
                GatewayRequest::new(PROVIDER, &url)?
            }
        };

        let budget: Arc<dyn RequestBudget> = Arc::new(SymbolBudgetCharge::new(
            Arc::clone(&self.quota),
            query.symbol.clone(),
        ));
        request = request
            .with_auth(Auth::Header {
                name: "Authorization",
                value: self.auth_header.clone(),
            })
            .with_budget(budget);

        let resp = self.gateway.get(&request).await?;
        Ok(TiingoPayload {
            body: resp.body,
            query: query.clone(),
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        match raw.query.endpoint {
            TiingoEndpoint::DailyEod => {
                let out = self.parse_eod(&raw, resolver)?;
                Ok(ProviderOutput::OhlcvBars {
                    figi: out.figi,
                    bars: out.bars,
                })
            }
            TiingoEndpoint::IexQuote => {
                let out = self.parse_iex_quote(&raw, resolver)?;
                Ok(ProviderOutput::Quote(out.quote))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use sentinel_core::{AssetClass, Protocol, RateLimitKind};

    use super::*;
    use crate::http::ScriptedTransport;
    use crate::rate_limit::RateLimiter;

    fn test_gateway() -> Arc<HttpGateway> {
        let rl = RateLimiter::token_bucket(100, 100.0).unwrap();
        Arc::new(HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            rl,
        ))
    }

    #[test]
    fn embedded_manifest_matches_spec_0010() {
        let m = ProviderManifest::from_toml_str(TIINGO_TOML).unwrap();
        assert_eq!(m.id.as_str(), "tiingo");
        assert_eq!(m.region, "US");
        assert_eq!(
            m.asset_classes,
            vec![
                AssetClass::Eq,
                AssetClass::Etf,
                AssetClass::Cur,
                AssetClass::Cc
            ]
        );
        assert_eq!(m.protocols, vec![Protocol::Rest]);
        assert!(!m.pit_vintages);
        assert!(m.byok_required);
        assert!(!m.commercial_redistribution_allowed);
        assert_eq!(m.contract_tests, vec!["tests/tiingo_contract.rs"]);
        assert_eq!(m.rate_limit.kind, RateLimitKind::TokenBucket);
        assert_eq!(m.rate_limit.requests, 50);
        assert_eq!(m.rate_limit.per_seconds, 3600);
        assert_eq!(m.rate_limit.burst, Some(10));
        // Confirm limiter constructs cleanly from manifest.
        RateLimiter::from_profile(&m.rate_limit).unwrap();
    }

    #[test]
    fn constructor_rejects_blank_or_multiline_token_without_echoing_it() {
        const BAD_TOKEN: &str = "secret\r\nX-Injected: 1";
        let err = Tiingo::new(
            test_gateway(),
            SecretString::new(BAD_TOKEN),
            TiingoConfig::default(),
            HashMap::new(),
        )
        .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidConfig(_)));
        assert!(!err.to_string().contains("secret"));
        assert!(!err.to_string().contains("X-Injected"));

        let blank = Tiingo::new(
            test_gateway(),
            SecretString::new("   "),
            TiingoConfig::default(),
            HashMap::new(),
        )
        .unwrap_err();
        assert!(matches!(blank, ProviderError::InvalidConfig(_)));
    }

    #[test]
    fn constructor_rejects_unsafe_symbol_path_characters() {
        let mut symbols = HashMap::new();
        symbols.insert(Figi::parse("BBG000B9XRY4").unwrap(), "../etc/passwd".into());
        let err = Tiingo::new(
            test_gateway(),
            SecretString::new("valid-token"),
            TiingoConfig::default(),
            symbols,
        )
        .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidConfig(_)));
    }
}
