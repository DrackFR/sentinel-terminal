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
//!   * `ex_date` = the vendor ex-date when present (`exDate` / `exDividendDate`), with
//!     or without `lastDatePrior`; only when it is absent is it derived as the next **B3
//!     trading session** after `lastDatePrior` (deterministic calendar in
//!     [`crate::official::b3_cotahist::calendar`]; never "next weekday").
//!     `record_date` = `lastDatePrior` (data com) when present, otherwise `None`. An
//!     action with **neither** date cannot be placed in time: it is dropped, logged and
//!     counted in [`BrapiOutput::undated_actions_dropped`].
//!   * `known_at` = `approvedOn`; when it is missing, the **first-capture instant** of the
//!     injectable [`Clock`] (Amendment A3), never the caller's `as_of_date`. Events whose
//!     `known_at` is after the request's `as_of_date` are dropped (no look-ahead).
//! * **Freshness (Rule D5):** 5-minute intraday -> [`FreshnessBadge::DelayedShort`]
//!   (`L`); end-of-day -> [`FreshnessBadge::DelayedEod`] (`*`).
//! * **Budget:** a configurable monthly request budget (default 500,000 for Brapi Pro)
//!   is enforced in addition to the token-bucket profile of `provider.toml`. **Every
//!   attempt** (429 retries included) is charged before dispatch, and the counter is keyed
//!   to the UTC calendar month of the injected clock, so rollover needs no reset.
//! * **BYOK:** the token is a [`SecretString`] sent as `Authorization: Bearer`; it is
//!   never placed in the URL or logged.
//! * **D1:** callers register `Figi -> vendor symbol` pairs (from the identity graph);
//!   the response symbol is resolved back through the [`EntityResolver`] and must match.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, CorporateActionEvent, CorporateActionKind, CurrencyCode, DataHubTopic,
    DataProvider, EntityResolver, Figi, FreshnessBadge, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, RequestBudget, SecretString};
use crate::manifest::{parse_manifest, BRAPI_TOML};
use crate::official::b3_cotahist::calendar::next_trading_session_after;
use crate::official::clock::{system_clock, Clock};
use crate::official::common::{
    date_to_ns, date_to_timestamp, parse_iso_date, provider_id, resolve_figi, timestamp_date,
    NANOS_PER_DAY,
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
    /// First-capture instant (injectable clock, taken when the body was received).
    pub captured_at: Timestamp,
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
    /// Corporate actions dropped because they had neither a vendor ex-date nor a
    /// `lastDatePrior` to derive one from.
    pub undated_actions_dropped: usize,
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
    #[serde(default, rename = "exDate", alias = "exDividendDate")]
    ex_date: Option<String>,
    label: Option<String>,
}

#[derive(Deserialize)]
struct StockRow {
    factor: f64,
    #[serde(rename = "approvedOn")]
    approved_on: Option<String>,
    #[serde(rename = "lastDatePrior")]
    last_date_prior: Option<String>,
    #[serde(default, rename = "exDate", alias = "exDividendDate")]
    ex_date: Option<String>,
    label: Option<String>,
}

#[derive(Debug)]
/// Monthly request quota keyed to the UTC calendar month of the injected clock.
struct MonthlyBudget {
    limit: u64,
    clock: Arc<dyn Clock>,
    /// `(year, month, attempts charged this month)`. Never held across an await.
    state: Mutex<(i16, i8, u64)>,
}

impl MonthlyBudget {
    fn period(&self) -> Result<(i16, i8), ProviderError> {
        let today = timestamp_date(self.clock.now())?;
        Ok((today.year(), today.month()))
    }

    fn used(&self) -> u64 {
        let Ok((y, m)) = self.period() else { return 0 };
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if (st.0, st.1) == (y, m) {
            st.2
        } else {
            0
        }
    }
}

impl RequestBudget for MonthlyBudget {
    fn charge(&self) -> Result<(), ProviderError> {
        let (y, m) = self.period()?;
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if (st.0, st.1) != (y, m) {
            *st = (y, m, 0); // billing-period rollover
        }
        if self.limit != 0 && st.2 >= self.limit {
            return Err(ProviderError::BudgetExhausted(format!(
                "{} of {} requests used in {y:04}-{m:02}",
                st.2, self.limit
            )));
        }
        st.2 += 1;
        Ok(())
    }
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
    clock: Arc<dyn Clock>,
    budget: Arc<MonthlyBudget>,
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
        let clock = system_clock();
        Ok(Self {
            manifest: parse_manifest(BRAPI_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            token,
            budget: Arc::new(MonthlyBudget {
                limit: config.monthly_budget,
                clock: Arc::clone(&clock),
                state: Mutex::new((0, 0, 0)),
            }),
            config,
            symbols,
            clock,
        })
    }

    /// Replaces the clock used for first-capture stamping and the billing period
    /// (tests use a fixed/advanceable clock). Resets the budget counter.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.budget = Arc::new(MonthlyBudget {
            limit: self.config.monthly_budget,
            clock: Arc::clone(&clock),
            state: Mutex::new((0, 0, 0)),
        });
        self.clock = clock;
        self
    }

    /// Billable attempts charged in the current (UTC calendar-month) billing period.
    #[must_use]
    pub fn requests_used(&self) -> u64 {
        self.budget.used()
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
        let start_ns = q.start.map(date_to_ns).transpose()?;
        let end_ns = q
            .end
            .map(|e| date_to_ns(e).map(|ns| i128::from(ns) + i128::from(NANOS_PER_DAY) - 1))
            .transpose()?;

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
                    i128::from(ts_ns.div_euclid(NANOS_PER_DAY)) * i128::from(NANOS_PER_DAY)
                        + i128::from(NANOS_PER_DAY)
                }
            };
            if visible_ns > as_of_ns
                || start_ns.is_some_and(|s| ts_ns < s)
                || end_ns.is_some_and(|e| i128::from(ts_ns) > e)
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
        let (actions, undated_actions_dropped) = match row.dividends {
            Some(d) => self.corporate_actions(&q.figi, &currency, &d, q.as_of, raw.captured_at)?,
            None => (Vec::new(), 0),
        };
        Ok(BrapiOutput {
            figi: q.figi.clone(),
            bars,
            corporate_actions: actions,
            freshness: q.interval.badge(),
            undated_actions_dropped,
        })
    }

    /// Corporate actions visible at `as_of`, plus the number of undatable actions dropped.
    fn corporate_actions(
        &self,
        figi: &Figi,
        currency: &CurrencyCode,
        d: &DividendsData,
        as_of: Timestamp,
        captured_at: Timestamp,
    ) -> Result<(Vec<CorporateActionEvent>, usize), ProviderError> {
        let mut out = Vec::new();
        let mut undated = 0usize;
        let mut push = |kind: CorporateActionKind,
                        last_prior: &Option<String>,
                        vendor_ex: &Option<String>,
                        approved: &Option<String>,
                        pay: Option<Date>,
                        ratio: (f64, f64),
                        cash: Option<f64>|
         -> Result<(), ProviderError> {
            // `lastDatePrior` (data com) is optional: it becomes the record date when
            // present and is only *required* to derive a missing ex-date.
            let data_com = last_prior
                .as_deref()
                .map(|s| parse_iso_date(PROVIDER, s))
                .transpose()?;
            // Vendor ex-date wins; otherwise the next B3 trading session (A3).
            let ex_date = match (vendor_ex, data_com) {
                (Some(e), _) => parse_iso_date(PROVIDER, e)?,
                (None, Some(data_com)) => next_trading_session_after(data_com)?,
                (None, None) => {
                    undated += 1;
                    tracing::warn!(
                        provider = PROVIDER,
                        kind = ?kind,
                        "corporate action without exDate or lastDatePrior dropped (undatable)"
                    );
                    return Ok(());
                }
            };
            // `approvedOn` is vendor data; without it, first-capture instant (A3).
            let known_at = match approved {
                Some(a) => date_to_timestamp(parse_iso_date(PROVIDER, a)?)?,
                None => captured_at,
            };
            if known_at > as_of {
                return Ok(());
            }
            out.push(CorporateActionEvent {
                figi: figi.clone(),
                kind,
                ex_date,
                record_date: data_com,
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
            push(kind, &c.last_date_prior, &c.ex_date, &c.approved_on, pay, (1.0, 1.0), Some(c.rate))?;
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
            push(kind, &s.last_date_prior, &s.ex_date, &s.approved_on, None, ratio, None)?;
        }
        out.sort_by_key(|e| (e.ex_date, e.known_at));
        Ok((out, undated))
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
        let url = format!("{}/{}", self.config.base_url.trim_end_matches('/'), query.symbol);
        let request = GatewayRequest::new(PROVIDER, &url)?
            .with_query("range", query.range)
            .with_query("interval", query.interval.as_param())
            .with_query("dividends", "true")
            .with_auth(Auth::Bearer(self.token.clone()))
            .with_budget(Arc::clone(&self.budget) as Arc<dyn RequestBudget>);
        let resp = self.gateway.get(&request).await?;
        Ok(BrapiPayload {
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
        let out = self.parse_bundle(&raw, resolver)?;
        Ok(ProviderOutput::OhlcvBars {
            figi: out.figi,
            bars: out.bars,
        })
    }
}
