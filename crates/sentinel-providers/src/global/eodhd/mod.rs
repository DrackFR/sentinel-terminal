//! EODHD connector (`eodhd.com`, SPEC-0010 section 4.1): global multi-exchange EOD,
//! personal / non-commercial BYOK tier (`commercial_redistribution_allowed = false`).
//!
//! * **Endpoints:**
//!   * Bulk EOD `/api/eod-bulk-last-day/{EXCHANGE}?fmt=json&filter=extended` (any of the
//!     60+ EODHD exchange codes, optional `date=`), see [`Eodhd::fetch_bulk_eod`].
//!   * Single-symbol EOD `/api/eod/{TICKER}.{EXCHANGE}?fmt=json`, plus the separate
//!     splits `/api/splits/...` and dividends `/api/div/...` endpoints, see
//!     [`Eodhd::fetch_history`] and the [`DataProvider`] TET cycle.
//! * **Quota accounting:** limiter tokens are EODHD *API calls*. A Bulk EOD request is
//!   dispatched with [`GatewayRequest::cost`] = [`BULK_EOD_CALL_COST`] (100), every other
//!   endpoint with [`SINGLE_CALL_COST`] (1). The same weight is charged, before **every
//!   attempt** (429 retries included), to a daily call budget keyed to the UTC day of the
//!   injected [`Clock`] (default [`DEFAULT_DAILY_CALL_BUDGET`]).
//! * **Raw vs adjusted (Rule D3):** only the traded `open/high/low/close/volume` become
//!   [`RawOhlcvBar`]s; `adjusted_close` is never read. Splits (`Split` / `ReverseSplit`)
//!   and dividends (`Dividend`, raw `unadjustedValue` only; the split-adjusted `value` is
//!   never read) become separate [`CorporateActionEvent`]s.
//! * **Point in time:** an EOD bar is visible only once its UTC day has ended. A
//!   dividend's `known_at` is its `declarationDate`; when the vendor omits it (and for
//!   every split, which carries no announcement date) it is the **first-capture
//!   instant** of the injectable [`Clock`], never the caller's `as_of_date`. Events whose
//!   `known_at` is after `as_of_date` are dropped (no look-ahead).
//! * **D1:** callers register `Figi -> EodhdSymbol` pairs from the identity graph; every
//!   vendor code (`TICKER.EXCHANGE`) is resolved back through the [`EntityResolver`]
//!   (trusted mappings only). Bulk rows that do not resolve are dropped and counted;
//!   FIGIs are never invented.
//! * **BYOK (Rule S5):** the token is a [`SecretString`] sent as the `api_token` query
//!   parameter through [`Auth::Query`]; it is injected only inside the transport and
//!   never appears in logs, `Debug` output or error messages.

mod parse;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, CorporateActionEvent, CorporateActionKind, CurrencyCode, DataHubTopic, DataProvider,
    EntityResolver, Figi, FreshnessBadge, ProviderId, ProviderManifest, ProviderOutput,
    ProviderRequest, RawOhlcvBar,
};

pub use parse::{
    parse_bulk_eod, parse_daily_eod, parse_dividends, parse_splits, EodhdBulkParse,
    EodhdBulkRecord, EodhdDailyRecord, EodhdDividendRecord, EodhdSplitRecord,
};

use self::parse::PROVIDER;
use crate::error::ProviderError;
use crate::global::time::date_known_at_for_exchange;
use crate::http::{Auth, GatewayRequest, HttpGateway, RequestBudget, SecretString};
use crate::manifest::parse_manifest;
use crate::official::clock::{system_clock, Clock};
use crate::official::common::{
    date_to_ns, provider_id, resolve_figi, timestamp_date, NANOS_PER_DAY,
};

/// `eodhd` manifest source.
pub const EODHD_TOML: &str = include_str!("provider.toml");
/// API root.
pub const DEFAULT_BASE_URL: &str = "https://eodhd.com/api";
/// Query parameter carrying the BYOK token.
pub const TOKEN_PARAM: &str = "api_token";
/// API calls charged by EODHD for one Bulk EOD request (one exchange).
pub const BULK_EOD_CALL_COST: u32 = 100;
/// API calls charged for single-symbol EOD, splits and dividends requests.
pub const SINGLE_CALL_COST: u32 = 1;
/// Default daily API-call allowance (EODHD paid plans: 100,000 calls/day).
pub const DEFAULT_DAILY_CALL_BUDGET: u64 = 100_000;

const MAX_TICKER_LEN: usize = 32;
const MAX_EXCHANGE_LEN: usize = 12;

/// Connector options.
#[derive(Debug, Clone)]
pub struct EodhdConfig {
    /// API root (`.../api`).
    pub base_url: String,
    /// API calls allowed per UTC day (`0` disables the guard; calls are still counted).
    pub daily_call_budget: u64,
    /// Whether the TET cycle also fetches the splits and dividends endpoints.
    pub include_corporate_actions: bool,
}

impl Default for EodhdConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            daily_call_budget: DEFAULT_DAILY_CALL_BUDGET,
            include_corporate_actions: true,
        }
    }
}

fn valid_ticker(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_TICKER_LEN
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn valid_exchange(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_EXCHANGE_LEN && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Validated EODHD exchange code (e.g. `US`, `LSE`, `XETRA`, `SA`): ASCII alphanumeric,
/// 1 to 12 bytes, so it is always a single safe URL path segment.
pub fn validate_exchange(exchange: &str) -> Result<&str, ProviderError> {
    if valid_exchange(exchange) {
        Ok(exchange)
    } else {
        Err(ProviderError::InvalidConfig(
            "EODHD exchange code must be 1-12 ASCII alphanumeric bytes".into(),
        ))
    }
}

/// Vendor symbol of one instrument (`TICKER.EXCHANGE`), supplied by the identity graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EodhdSymbol {
    ticker: String,
    exchange: String,
    currency: CurrencyCode,
}

impl EodhdSymbol {
    /// Validates the ticker (`[A-Za-z0-9_-]`, 1 to 32 bytes) and exchange code.
    /// `currency` is the trading currency (used for split events and dividends whose
    /// row carries no currency).
    pub fn new(
        ticker: &str,
        exchange: &str,
        currency: CurrencyCode,
    ) -> Result<Self, ProviderError> {
        if !valid_ticker(ticker) {
            return Err(ProviderError::InvalidConfig(
                "EODHD ticker must be 1-32 bytes of [A-Za-z0-9_-]".into(),
            ));
        }
        validate_exchange(exchange)?;
        Ok(Self {
            ticker: ticker.to_owned(),
            exchange: exchange.to_owned(),
            currency,
        })
    }

    /// Ticker without the exchange suffix.
    #[must_use]
    pub fn ticker(&self) -> &str {
        &self.ticker
    }

    /// Exchange code.
    #[must_use]
    pub fn exchange(&self) -> &str {
        &self.exchange
    }

    /// Trading currency.
    #[must_use]
    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    /// Vendor code `TICKER.EXCHANGE` (the identity-graph key).
    #[must_use]
    pub fn code(&self) -> String {
        format!("{}.{}", self.ticker, self.exchange)
    }
}

/// Single-symbol vendor query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EodhdQuery {
    /// Canonical instrument.
    pub figi: Figi,
    /// Vendor symbol.
    pub symbol: EodhdSymbol,
    /// Inclusive first day (`from=`).
    pub start: Option<Date>,
    /// Inclusive last day (`to=`).
    pub end: Option<Date>,
    /// Knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw single-symbol payload.
#[derive(Clone)]
pub struct EodhdPayload {
    /// `/api/eod/...` body.
    pub eod: Vec<u8>,
    /// `/api/splits/...` body, when fetched.
    pub splits: Option<Vec<u8>>,
    /// `/api/div/...` body, when fetched.
    pub dividends: Option<Vec<u8>>,
    /// Originating query.
    pub query: EodhdQuery,
    /// First-capture instant (injectable clock, taken when the bodies were received).
    pub captured_at: Timestamp,
}

impl std::fmt::Debug for EodhdPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EodhdPayload")
            .field("eod_bytes", &self.eod.len())
            .field("splits_bytes", &self.splits.as_ref().map(Vec::len))
            .field("dividends_bytes", &self.dividends.as_ref().map(Vec::len))
            .field("query", &self.query)
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

/// Transformed single-symbol answer: raw bars and corporate actions kept apart (D3).
#[derive(Debug, Clone)]
pub struct EodhdHistory {
    /// Canonical instrument.
    pub figi: Figi,
    /// Raw traded OHLCV, ascending.
    pub bars: Vec<RawOhlcvBar>,
    /// Splits and dividends visible at `as_of`, by `(ex_date, known_at)`.
    pub corporate_actions: Vec<CorporateActionEvent>,
    /// Freshness badge of the bars (`*`).
    pub freshness: FreshnessBadge,
    /// Dividends dropped because the vendor sent only the split-adjusted `value`.
    pub dividends_without_raw_amount: usize,
}

/// One resolved Bulk EOD bar.
#[derive(Debug, Clone, PartialEq)]
pub struct EodhdBulkBar {
    /// Canonical instrument (trusted resolver mapping).
    pub figi: Figi,
    /// Trading day.
    pub date: Date,
    /// Raw traded OHLCV.
    pub bar: RawOhlcvBar,
}

/// Transformed Bulk EOD answer for one exchange.
#[derive(Debug, Clone)]
pub struct EodhdBulkOutput {
    /// Exchange code requested.
    pub exchange: String,
    /// Resolved raw bars, in payload order.
    pub bars: Vec<EodhdBulkBar>,
    /// Rows dropped because `TICKER.EXCHANGE` has no trusted canonical mapping (D1).
    pub unresolved_rows: usize,
    /// Rows dropped because a raw price was missing.
    pub incomplete_rows: usize,
    /// Rows dropped because their trading day had not ended at `as_of` (no look-ahead).
    pub not_yet_visible_rows: usize,
    /// Freshness badge (`*`).
    pub freshness: FreshnessBadge,
    /// API calls charged for this exchange (excluding 429 retries).
    pub api_calls: u64,
}

/// Daily API-call quota keyed to the UTC day of the injected clock.
#[derive(Debug)]
struct DailyCallQuota {
    limit: u64,
    clock: Arc<dyn Clock>,
    /// `(UTC day, calls charged that day)`. Never held across an await.
    state: Mutex<(Option<Date>, u64)>,
}

impl DailyCallQuota {
    fn new(limit: u64, clock: Arc<dyn Clock>) -> Self {
        Self {
            limit,
            clock,
            state: Mutex::new((None, 0)),
        }
    }

    fn used(&self) -> u64 {
        let Ok(today) = timestamp_date(self.clock.now()) else {
            return 0;
        };
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.0 == Some(today) {
            st.1
        } else {
            0
        }
    }

    fn charge(&self, calls: u64) -> Result<(), ProviderError> {
        let today = timestamp_date(self.clock.now())?;
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.0 != Some(today) {
            *st = (Some(today), 0); // UTC day rollover
        }
        let after = st.1.saturating_add(calls);
        if self.limit != 0 && after > self.limit {
            return Err(ProviderError::BudgetExhausted(format!(
                "{} of {} EODHD API calls used on {today}; request needs {calls}",
                st.1, self.limit
            )));
        }
        st.1 = after;
        Ok(())
    }
}

/// Charges one request's API-call weight to the shared daily quota on every attempt.
struct CallCharge {
    quota: Arc<DailyCallQuota>,
    calls: u64,
}

impl RequestBudget for CallCharge {
    fn charge(&self) -> Result<(), ProviderError> {
        self.quota.charge(self.calls)
    }
}

/// EODHD provider.
#[derive(Debug, Clone)]
pub struct Eodhd {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    token: SecretString,
    config: EodhdConfig,
    symbols: HashMap<Figi, EodhdSymbol>,
    clock: Arc<dyn Clock>,
    quota: Arc<DailyCallQuota>,
}

impl Eodhd {
    /// Connector with the bundled manifest. `symbols` maps canonical FIGIs to EODHD
    /// symbols (supplied by the identity graph; never invented here).
    pub fn new(
        gateway: Arc<HttpGateway>,
        token: SecretString,
        config: EodhdConfig,
        symbols: HashMap<Figi, EodhdSymbol>,
    ) -> Result<Self, ProviderError> {
        let clock = system_clock();
        Ok(Self {
            manifest: parse_manifest(EODHD_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            token,
            quota: Arc::new(DailyCallQuota::new(
                config.daily_call_budget,
                Arc::clone(&clock),
            )),
            config,
            symbols,
            clock,
        })
    }

    /// Replaces the clock used for first-capture stamping and the quota day (tests use
    /// a fixed/advanceable clock). Resets the call counter.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.quota = Arc::new(DailyCallQuota::new(
            self.config.daily_call_budget,
            Arc::clone(&clock),
        ));
        self.clock = clock;
        self
    }

    /// API calls charged in the current UTC day (every attempt, retries included).
    #[must_use]
    pub fn api_calls_used(&self) -> u64 {
        self.quota.used()
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.config.base_url.trim_end_matches('/'))
    }

    /// Authenticated, quota-weighted request (`fmt=json`, `api_token` via [`Auth::Query`]).
    fn request(&self, path: &str, cost: u32) -> Result<GatewayRequest, ProviderError> {
        Ok(GatewayRequest::new(PROVIDER, &self.url(path))?
            .with_query("fmt", "json")
            .with_cost(cost)
            .with_auth(Auth::Query {
                name: TOKEN_PARAM,
                value: self.token.clone(),
            })
            .with_budget(Arc::new(CallCharge {
                quota: Arc::clone(&self.quota),
                calls: u64::from(cost),
            }) as Arc<dyn RequestBudget>))
    }

    /// Bulk EOD for one exchange (`date = None`: last trading day), resolved to
    /// canonical FIGIs. Costs [`BULK_EOD_CALL_COST`] API calls per attempt.
    pub async fn fetch_bulk_eod(
        &self,
        exchange: &str,
        date: Option<Date>,
        as_of: Timestamp,
        resolver: &dyn EntityResolver,
    ) -> Result<EodhdBulkOutput, ProviderError> {
        let exchange = validate_exchange(exchange)?;
        let mut request = self
            .request(&format!("eod-bulk-last-day/{exchange}"), BULK_EOD_CALL_COST)?
            .with_query("filter", "extended");
        if let Some(d) = date {
            request = request.with_query("date", d.to_string());
        }
        let resp = self.gateway.get(&request).await?;
        let out = self.resolve_bulk(exchange, &resp.body, as_of, resolver)?;
        tracing::debug!(
            provider = PROVIDER,
            exchange,
            bars = out.bars.len(),
            unresolved = out.unresolved_rows,
            incomplete = out.incomplete_rows,
            not_yet_visible = out.not_yet_visible_rows,
            "bulk eod transformed"
        );
        Ok(out)
    }

    /// Bulk EOD body -> resolved raw bars (pure, offline). Rows are resolved as
    /// `CODE.EXCHANGE` through trusted mappings only (D1).
    pub fn resolve_bulk(
        &self,
        exchange: &str,
        body: &[u8],
        as_of: Timestamp,
        resolver: &dyn EntityResolver,
    ) -> Result<EodhdBulkOutput, ProviderError> {
        let exchange = validate_exchange(exchange)?;
        let parsed = parse_bulk_eod(body)?;
        let as_of_ns = as_of.as_nanosecond();
        let mut out = EodhdBulkOutput {
            exchange: exchange.to_owned(),
            bars: Vec::with_capacity(parsed.records.len()),
            unresolved_rows: 0,
            incomplete_rows: parsed.incomplete_rows,
            not_yet_visible_rows: 0,
            freshness: FreshnessBadge::DelayedEod,
            api_calls: u64::from(BULK_EOD_CALL_COST),
        };
        let mut vendor = String::with_capacity(MAX_TICKER_LEN + 1 + exchange.len());
        for rec in parsed.records {
            if !eod_visible(rec.bar.timestamp_ns, as_of_ns) {
                out.not_yet_visible_rows += 1;
                continue;
            }
            vendor.clear();
            vendor.push_str(&rec.code);
            vendor.push('.');
            vendor.push_str(exchange);
            match resolve_figi(resolver, &self.id, &vendor)? {
                Some(figi) => out.bars.push(EodhdBulkBar {
                    figi,
                    date: rec.date,
                    bar: rec.bar,
                }),
                None => out.unresolved_rows += 1,
            }
        }
        Ok(out)
    }

    /// Full single-symbol TET cycle: raw bars plus separate splits/dividends.
    pub async fn fetch_history(
        &self,
        req: &ProviderRequest,
        resolver: &dyn EntityResolver,
    ) -> Result<EodhdHistory, CoreError> {
        let query = self.transform_query(req)?;
        let raw = self.extract_raw(&query).await?;
        Ok(self.parse_history(&raw, resolver)?)
    }

    /// Splits a single-symbol payload into raw bars + corporate actions (pure, offline).
    pub fn parse_history(
        &self,
        raw: &EodhdPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<EodhdHistory, ProviderError> {
        let q = &raw.query;
        // D1: the vendor code must resolve (trusted) to the requested instrument.
        let code = q.symbol.code();
        let resolved = resolve_figi(resolver, &self.id, &code)?;
        if resolved.as_ref() != Some(&q.figi) {
            return Err(ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: code,
            });
        }
        let as_of_ns = q.as_of.as_nanosecond();
        let start_ns = q.start.map(date_to_ns).transpose()?;
        let end_ns = q.end.map(date_to_ns).transpose()?;
        let mut bars: Vec<RawOhlcvBar> = parse_daily_eod(&raw.eod)?
            .into_iter()
            .map(|r| r.bar)
            .filter(|b| {
                eod_visible(b.timestamp_ns, as_of_ns)
                    && start_ns.is_none_or(|s| b.timestamp_ns >= s)
                    && end_ns.is_none_or(|e| b.timestamp_ns <= e)
            })
            .collect();
        bars.sort_by_key(|b| b.timestamp_ns);

        let mut actions = Vec::new();
        if let Some(body) = &raw.splits {
            for s in parse_splits(body)? {
                // Splits carry no announcement date: first-capture instant (A3).
                let kind = if s.new_shares > s.old_shares {
                    CorporateActionKind::Split
                } else if s.new_shares < s.old_shares {
                    CorporateActionKind::ReverseSplit
                } else {
                    continue; // 1:1 is not an event
                };
                push_visible(
                    &mut actions,
                    q.as_of,
                    CorporateActionEvent {
                        figi: q.figi.clone(),
                        kind,
                        ex_date: s.ex_date,
                        record_date: None,
                        pay_date: None,
                        known_at: raw.captured_at,
                        ratio_numerator: s.new_shares,
                        ratio_denominator: s.old_shares,
                        cash_amount: None,
                        currency: q.symbol.currency().clone(),
                        source_provider: self.id.clone(),
                    },
                );
            }
        }
        let mut dividends_without_raw_amount = 0usize;
        if let Some(body) = &raw.dividends {
            for d in parse_dividends(body)? {
                let Some(amount) = d.raw_amount else {
                    dividends_without_raw_amount += 1;
                    tracing::warn!(
                        provider = PROVIDER,
                        "dividend without unadjustedValue dropped (adjusted value never used)"
                    );
                    continue;
                };
                let known_at = match d.declaration_date {
                    Some(decl) => date_known_at_for_exchange(decl, q.symbol.exchange())?,
                    None => raw.captured_at,
                };
                let currency = match d.currency.as_deref().map(CurrencyCode::parse) {
                    Some(Ok(c)) => c,
                    _ => q.symbol.currency().clone(),
                };
                push_visible(
                    &mut actions,
                    q.as_of,
                    CorporateActionEvent {
                        figi: q.figi.clone(),
                        kind: CorporateActionKind::Dividend,
                        ex_date: d.ex_date,
                        record_date: d.record_date,
                        pay_date: d.payment_date,
                        known_at,
                        ratio_numerator: 1.0,
                        ratio_denominator: 1.0,
                        cash_amount: Some(amount),
                        currency,
                        source_provider: self.id.clone(),
                    },
                );
            }
        }
        actions.sort_by_key(|e| (e.ex_date, e.known_at));
        Ok(EodhdHistory {
            figi: q.figi.clone(),
            bars,
            corporate_actions: actions,
            freshness: FreshnessBadge::DelayedEod,
            dividends_without_raw_amount,
        })
    }
}

/// Keeps an event only if it was knowable at `as_of` (no look-ahead).
fn push_visible(out: &mut Vec<CorporateActionEvent>, as_of: Timestamp, ev: CorporateActionEvent) {
    if ev.known_at <= as_of {
        out.push(ev);
    }
}

/// An EOD bar is only knowable once its UTC day has ended.
fn eod_visible(day_start_ns: i64, as_of_ns: i128) -> bool {
    i128::from(day_start_ns) + i128::from(NANOS_PER_DAY) <= as_of_ns
}

impl DataProvider for Eodhd {
    type VendorQuery = EodhdQuery;
    type RawPayload = EodhdPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MarketQuote(figi) = &req.topic else {
            return Err(
                ProviderError::Unsupported("eodhd serves market:quote:<FIGI> only".into()).into(),
            );
        };
        let symbol = self.symbols.get(figi).ok_or_else(|| {
            ProviderError::Unsupported(format!("no EODHD symbol registered for {figi}"))
        })?;
        Ok(EodhdQuery {
            figi: figi.clone(),
            symbol: symbol.clone(),
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let code = query.symbol.code();
        let mut eod = self
            .request(&format!("eod/{code}"), SINGLE_CALL_COST)?
            .with_query("period", "d")
            .with_query("order", "a");
        if let Some(s) = query.start {
            eod = eod.with_query("from", s.to_string());
        }
        if let Some(e) = query.end {
            eod = eod.with_query("to", e.to_string());
        }
        let eod = self.gateway.get(&eod).await?.body;
        let (splits, dividends) = if self.config.include_corporate_actions {
            let splits = self.request(&format!("splits/{code}"), SINGLE_CALL_COST)?;
            let splits = self.gateway.get(&splits).await?.body;
            let divs = self.request(&format!("div/{code}"), SINGLE_CALL_COST)?;
            let divs = self.gateway.get(&divs).await?.body;
            (Some(splits), Some(divs))
        } else {
            (None, None)
        };
        Ok(EodhdPayload {
            eod,
            splits,
            dividends,
            query: query.clone(),
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let out = self.parse_history(&raw, resolver)?;
        Ok(ProviderOutput::OhlcvBars {
            figi: out.figi,
            bars: out.bars,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::official::clock::FixedClock;

    #[test]
    fn manifest_is_valid_and_non_redistributable() {
        let m = parse_manifest(EODHD_TOML).unwrap();
        assert_eq!(m.id.as_str(), "eodhd");
        assert_eq!(m.region, "Global");
        assert!(m.byok_required);
        assert!(!m.pit_vintages);
        assert!(!m.commercial_redistribution_allowed);
        assert!(m.rate_limit.burst.unwrap_or(m.rate_limit.requests) >= BULK_EOD_CALL_COST);
    }

    #[test]
    fn symbols_and_exchanges_are_path_safe() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let s = EodhdSymbol::new("BRK-B", "US", usd.clone()).unwrap();
        assert_eq!(s.code(), "BRK-B.US");
        for bad in ["", "A/B", "A.B", "A?x", "A B", "%2F"] {
            assert!(EodhdSymbol::new(bad, "US", usd.clone()).is_err(), "{bad}");
        }
        for bad in ["", "U/S", "US?", "THIRTEENCHARS"] {
            assert!(validate_exchange(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn daily_quota_charges_weights_and_rolls_over_by_utc_day() {
        let day1: Timestamp = "2026-12-07T23:00:00Z".parse().unwrap();
        let q = DailyCallQuota::new(150, Arc::new(FixedClock(day1)));
        q.charge(100).unwrap();
        assert_eq!(q.used(), 100);
        assert!(matches!(
            q.charge(100),
            Err(ProviderError::BudgetExhausted(_))
        ));
        assert_eq!(q.used(), 100, "a refused charge is not counted");
        q.charge(50).unwrap();
        assert_eq!(q.used(), 150);

        let day2: Timestamp = "2026-12-08T00:00:01Z".parse().unwrap();
        let q2 = DailyCallQuota {
            clock: Arc::new(FixedClock(day2)),
            limit: 150,
            state: Mutex::new(*q.state.lock().unwrap()),
        };
        assert_eq!(q2.used(), 0);
        q2.charge(100).unwrap();
        assert_eq!(q2.used(), 100);
    }

    #[test]
    fn bars_are_visible_only_after_their_utc_day_ends() {
        let day = date_to_ns(jiff::civil::date(2026, 12, 4)).unwrap();
        let end = i128::from(day) + i128::from(NANOS_PER_DAY);
        assert!(!eod_visible(day, end - 1));
        assert!(eod_visible(day, end));
    }
}
