//! Brapi Pro connector (`brapi.dev`): B3 equities, FIIs, Tesouro, debentures, options
//! and futures, BYOK.
//!
//! * **Raw vs adjusted (Rule D3):** only the traded `open/high/low/close/volume` of
//!   `historicalDataPrice` become [`RawOhlcvBar`]s. `adjustedClose` is never read, so an
//!   adjusted series can never become the stored price series.
//! * **Corporate actions:** `dividendsData` is split into [`CorporateActionEvent`]s,
//!   stored apart from prices:
//!   * `cashDividends` -> `Dividend` (labels `DIVIDENDO`, `RENDIMENTO`) or `Jcp`
//!     (`JRS CAP PROPRIO` / `JUROS` / `JCP`); other cash labels (capital returns) are skipped.
//!   * `stockDividends` -> `Split` (`DESDOBRAMENTO`, `factor` new shares per old),
//!     `ReverseSplit` (`GRUPAMENTO`, `factor` old shares per new) or `Bonus`
//!     (`BONIFICACAO`, `factor` read as a percentage, e.g. `10` = 11 new per 10 old).
//!   * `ex_date` = first weekday after `lastDatePrior` (the last "data com"); exchange
//!     holidays are not modelled, which can only make `ex_date` earlier by a holiday.
//!   * `known_at` = `approvedOn`; events approved after the request's `as_of_date` are
//!     dropped (no look-ahead).
//! * **Freshness (Rule D5):** 5-minute intraday -> [`FreshnessBadge::DelayedShort`]
//!   (`L`); end-of-day -> [`FreshnessBadge::DelayedEod`] (`*`).
//! * **Budget:** a configurable monthly request budget (default 500,000 for Brapi Pro)
//!   is enforced in addition to the token-bucket profile of `provider.toml`.
//! * **BYOK:** the token is a [`SecretString`] sent as `Authorization: Bearer`; it is
//!   never placed in the URL or logged.
//! * **D1:** callers register `Figi -> vendor symbol` pairs (from the identity graph);
//!   the response symbol is resolved back through the [`EntityResolver`] and must match.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::{Timestamp, ToSpan};
use sentinel_core::{
    CoreError, CorporateActionEvent, CorporateActionKind, CurrencyCode, DataHubTopic,
    DataProvider, EntityResolver, Figi, FreshnessBadge, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::manifest::{parse_manifest, BRAPI_TOML};
use crate::official::common::{
    date_to_ns, date_to_timestamp, parse_iso_date, provider_id, resolve_figi, NANOS_PER_DAY,
};

const PROVIDER: &str = "brapi";
/// Quote endpoint root.
pub const DEFAULT_BASE_URL: &str = "https://brapi.dev/api/quote";
/// Brapi Pro monthly request allowance.
pub const PRO_MONTHLY_BUDGET: u64 = 500_000;

/// Bar interval requested from Brapi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrapiInterval {
    /// 5-minute intraday bars (delayed, badge `L`).
    Min5,
    /// Daily bars (end of day, badge `*`).
    Day1,
}

impl BrapiInterval {
    const fn as_param(self) -> &'static str {
        match self {
            Self::Min5 => "5m",
            Self::Day1 => "1d",
        }
    }

    /// Freshness badge of this interval (Rule D5).
    #[must_use]
    pub const fn badge(self) -> FreshnessBadge {
        match self {
            Self::Min5 => FreshnessBadge::DelayedShort,
            Self::Day1 => FreshnessBadge::DelayedEod,
        }
    }
}

/// Connector options.
#[derive(Debug, Clone)]
pub struct BrapiConfig {
    /// Quote endpoint root.
    pub base_url: String,
    /// Bar interval.
    pub interval: BrapiInterval,
    /// Requests allowed per month (`0` disables the guard).
    pub monthly_budget: u64,
}

impl Default for BrapiConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            interval: BrapiInterval::Day1,
            monthly_budget: PRO_MONTHLY_BUDGET,
        }
    }
}

/// Vendor query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrapiQuery {
    /// Canonical instrument.
    pub figi: Figi,
    /// Vendor symbol (e.g. `PETR4`).
    pub symbol: String,
    /// Brapi `range` parameter.
    pub range: &'static str,
    /// Bar interval.
    pub interval: BrapiInterval,
    /// Inclusive first day to keep.
    pub start: Option<Date>,
    /// Inclusive last day to keep.
    pub end: Option<Date>,
    /// Knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw payload.
#[derive(Debug, Clone)]
pub struct BrapiPayload {
    /// Response body.
    pub body: Vec<u8>,
    /// Originating query.
    pub query: BrapiQuery,
}

/// Fully transformed Brapi answer: raw bars and corporate actions kept apart (Rule D3).
#[derive(Debug, Clone)]
pub struct BrapiOutput {
    /// Canonical instrument.
    pub figi: Figi,
    /// Raw traded OHLCV.
    pub bars: Vec<RawOhlcvBar>,
    /// Dated corporate actions.
    pub corporate_actions: Vec<CorporateActionEvent>,
    /// Freshness badge for the bars.
    pub freshness: FreshnessBadge,
}

#[derive(Deserialize)]
struct Envelope {
    results: Vec<ResultRow>,
}

#[derive(Deserialize)]
struct ResultRow {
    symbol: String,
    currency: Option<String>,
    #[serde(default, rename = "historicalDataPrice")]
    historical: Vec<BarRow>,
    #[serde(rename = "dividendsData")]
    dividends: Option<DividendsData>,
}

// `adjustedClose` is deliberately not modelled (Rule D3).
#[derive(Deserialize)]
struct BarRow {
    date: i64,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
}

#[derive(Deserialize)]
struct DividendsData {
    #[serde(default, rename = "cashDividends")]
    cash: Vec<CashRow>,
    #[serde(default, rename = "stockDividends")]
    stock: Vec<StockRow>,
}

#[derive(Deserialize)]
struct CashRow {
    rate: f64,
    #[serde(rename = "paymentDate")]
    payment_date: Option<String>,
    #[serde(rename = "approvedOn")]
    approved_on: Option<String>,
    #[serde(rename = "lastDatePrior")]
    last_date_prior: Option<String>,
    label: Option<String>,
}

#[derive(Deserialize)]
struct StockRow {
    factor: f64,
    #[serde(rename = "approvedOn")]
    approved_on: Option<String>,
    #[serde(rename = "lastDatePrior")]
    last_date_prior: Option<String>,
    label: Option<String>,
}

/// Brapi Pro provider.
#[derive(Debug, Clone)]
pub struct Brapi {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    token: SecretString,
    config: BrapiConfig,
    symbols: HashMap<Figi, String>,
    used: Arc<AtomicU64>,
}

/// First weekday strictly after `d`.
fn next_weekday(d: Date) -> Result<Date, ProviderError> {
    let mut next = d
        .checked_add(1.day())
        .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?;
    while matches!(next.weekday(), Weekday::Saturday | Weekday::Sunday) {
        next = next
            .checked_add(1.day())
            .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?;
    }
    Ok(next)
}

fn range_for(interval: BrapiInterval, start: Option<Date>, end: Option<Date>) -> &'static str {
    let days = match (start, end) {
        (Some(s), Some(e)) => i64::from((e.since(s).map(|sp| sp.get_days()).unwrap_or(0)).max(0)),
        _ => 0,
    };
    match interval {
        BrapiInterval::Min5 => {
            if days <= 1 {
                "1d"
            } else {
                "5d"
            }
        }
        BrapiInterval::Day1 => match days {
            0 => "1mo",
            1..=31 => "1mo",
            32..=93 => "3mo",
            94..=186 => "6mo",
            187..=366 => "1y",
            367..=731 => "2y",
            732..=1827 => "5y",
            1828..=3653 => "10y",
            _ => "max",
        },
    }
}

impl Brapi {
    /// Connector with the bundled manifest. `symbols` maps canonical FIGIs to Brapi
    /// symbols (supplied by the identity graph; never invented here).
    pub fn new(
        gateway: Arc<HttpGateway>,
        token: SecretString,
        config: BrapiConfig,
        symbols: HashMap<Figi, String>,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(BRAPI_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            token,
            config,
            symbols,
            used: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Requests issued in the current budget period.
    #[must_use]
    pub fn requests_used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }

    /// Starts a new monthly budget period.
    pub fn reset_budget(&self) {
        self.used.store(0, Ordering::Relaxed);
    }

    fn consume_budget(&self) -> Result<(), ProviderError> {
        let budget = self.config.monthly_budget;
        if budget == 0 {
            self.used.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        self.used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |u| {
                (u < budget).then_some(u + 1)
            })
            .map(|_| ())
            .map_err(|u| ProviderError::BudgetExhausted(format!("{u} of {budget} requests used")))
    }

    /// Runs the full TET cycle and returns raw bars, corporate actions and the badge.
    pub async fn fetch(
        &self,
        req: &ProviderRequest,
        resolver: &dyn EntityResolver,
    ) -> Result<BrapiOutput, CoreError> {
        let query = self.transform_query(req)?;
        let raw = self.extract_raw(&query).await?;
        Ok(self.parse_bundle(&raw, resolver)?)
    }

    /// Splits a payload into raw bars + corporate actions (pure, offline).
    pub fn parse_bundle(
        &self,
        raw: &BrapiPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<BrapiOutput, ProviderError> {
        let q = &raw.query;
        let env: Envelope = sonic_rs::from_slice(&raw.body)
            .map_err(|e| ProviderError::parse(PROVIDER, format!("quote json: {e}")))?;
        let row = env
            .results
            .into_iter()
            .find(|r| r.symbol.eq_ignore_ascii_case(&q.symbol))
            .ok_or_else(|| {
                ProviderError::parse(PROVIDER, format!("no result for `{}`", q.symbol))
            })?;
        // D1: the vendor symbol must resolve to the requested canonical instrument.
        let resolved = resolve_figi(resolver, &self.id, &row.symbol)?.ok_or_else(|| {
            ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: row.symbol.clone(),
            }
        })?;
        if resolved != q.figi {
            return Err(ProviderError::Unresolved {
                provider: PROVIDER,
                symbol: row.symbol,
            });
        }
        let as_of_ns = q.as_of.as_nanosecond();
        let (start_ns, end_ns) = (
            q.start.map(date_to_ns),
            q.end.map(|e| date_to_ns(e) + NANOS_PER_DAY - 1),
        );

        let mut bars = Vec::with_capacity(row.historical.len());
        for b in &row.historical {
            let (Some(open), Some(high), Some(low), Some(close)) = (b.open, b.high, b.low, b.close)
            else {
                continue; // no-trade rows carry nulls
            };
            let ts_ns = b.date.saturating_mul(1_000_000_000);
            let visible_ns = match q.interval {
                BrapiInterval::Min5 => i128::from(ts_ns),
                // An EOD bar is only knowable once its UTC day has ended.
                BrapiInterval::Day1 => {
                    i128::from(ts_ns.div_euclid(NANOS_PER_DAY) * NANOS_PER_DAY + NANOS_PER_DAY)
                }
            };
            if visible_ns > as_of_ns
                || start_ns.is_some_and(|s| ts_ns < s)
                || end_ns.is_some_and(|e| ts_ns > e)
            {
                continue;
            }
            bars.push(RawOhlcvBar {
                timestamp_ns: ts_ns,
                open,
                high,
                low,
                close,
                volume: b.volume.unwrap_or(0.0),
            });
        }
        bars.sort_by_key(|b| b.timestamp_ns);

        let currency = CurrencyCode::parse(row.currency.as_deref().unwrap_or("BRL"))?;
        let actions = match row.dividends {
            Some(d) => self.corporate_actions(&q.figi, &currency, &d, q.as_of)?,
            None => Vec::new(),
        };
        Ok(BrapiOutput {
            figi: q.figi.clone(),
            bars,
            corporate_actions: actions,
            freshness: q.interval.badge(),
        })
    }

    fn corporate_actions(
        &self,
        figi: &Figi,
        currency: &CurrencyCode,
        d: &DividendsData,
        as_of: Timestamp,
    ) -> Result<Vec<CorporateActionEvent>, ProviderError> {
        let mut out = Vec::new();
        let mut push = |kind,
                        last_prior: &Option<String>,
                        approved: &Option<String>,
                        pay: Option<Date>,
                        ratio: (f64, f64),
                        cash: Option<f64>|
         -> Result<(), ProviderError> {
            let Some(last_prior) = last_prior else {
                return Ok(());
            };
            let data_com = parse_iso_date(PROVIDER, last_prior)?;
            let known_at = match approved {
                Some(a) => date_to_timestamp(parse_iso_date(PROVIDER, a)?)?,
                None => as_of,
            };
            if known_at > as_of {
                return Ok(());
            }
            out.push(CorporateActionEvent {
                figi: figi.clone(),
                kind,
                ex_date: next_weekday(data_com)?,
                record_date: Some(data_com),
                pay_date: pay,
                known_at,
                ratio_numerator: ratio.0,
                ratio_denominator: ratio.1,
                cash_amount: cash,
                currency: currency.clone(),
                source_provider: self.id.clone(),
            });
            Ok(())
        };
        for c in &d.cash {
            let label = c.label.as_deref().unwrap_or("").to_ascii_uppercase();
            let kind = if label.contains("JUROS") || label.contains("JCP") || label.contains("CAP PROPRIO")
            {
                CorporateActionKind::Jcp
            } else if label.contains("DIVIDEND") || label.contains("RENDIMENTO") {
                CorporateActionKind::Dividend
            } else {
                continue;
            };
            let pay = match &c.payment_date {
                Some(p) => Some(parse_iso_date(PROVIDER, p)?),
                None => None,
            };
            push(kind, &c.last_date_prior, &c.approved_on, pay, (1.0, 1.0), Some(c.rate))?;
        }
        for s in &d.stock {
            if !(s.factor.is_finite() && s.factor > 0.0) {
                continue;
            }
            let label = s.label.as_deref().unwrap_or("").to_ascii_uppercase();
            let (kind, ratio) = if label.contains("DESDOBRAMENTO") {
                (CorporateActionKind::Split, (s.factor, 1.0))
            } else if label.contains("GRUPAMENTO") {
                (CorporateActionKind::ReverseSplit, (1.0, s.factor))
            } else if label.contains("BONIFICACAO") || label.contains("BONIFICAÇÃO") {
                (CorporateActionKind::Bonus, (100.0 + s.factor, 100.0))
            } else {
                continue;
            };
            push(kind, &s.last_date_prior, &s.approved_on, None, ratio, None)?;
        }
        out.sort_by_key(|e| (e.ex_date, e.known_at));
        Ok(out)
    }
}

impl DataProvider for Brapi {
    type VendorQuery = BrapiQuery;
    type RawPayload = BrapiPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MarketQuote(figi) = &req.topic else {
            return Err(
                ProviderError::Unsupported("brapi serves market:quote:<FIGI> only".into()).into(),
            );
        };
        let symbol = self.symbols.get(figi).ok_or_else(|| {
            ProviderError::Unsupported(format!("no Brapi symbol registered for {figi}"))
        })?;
        Ok(BrapiQuery {
            figi: figi.clone(),
            symbol: symbol.clone(),
            range: range_for(self.config.interval, req.start, req.end),
            interval: self.config.interval,
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        self.consume_budget()?;
        let url = format!("{}/{}", self.config.base_url.trim_end_matches('/'), query.symbol);
        let request = GatewayRequest::new(PROVIDER, &url)?
            .with_query("range", query.range)
            .with_query("interval", query.interval.as_param())
            .with_query("dividends", "true")
            .with_auth(Auth::Bearer(self.token.clone()));
        let resp = self.gateway.get(&request).await?;
        Ok(BrapiPayload {
            body: resp.body,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let out = self.parse_bundle(&raw, resolver)?;
        Ok(ProviderOutput::OhlcvBars {
            figi: out.figi,
            bars: out.bars,
        })
    }
}
