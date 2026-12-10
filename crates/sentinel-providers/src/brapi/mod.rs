//! Brapi Pro connector (`brapi.dev`): B3 equities, FIIs, Tesouro, debentures, options
//! and futures, BYOK.
//!
//! * **Raw vs adjusted (Rule D3):** brapi's `open/high/low/close` (and the cash `rate`)
//!   are expressed in the scale of the split/reverse-split/bonus **adjusted** quotes
//!   (brapi OpenAPI: `rate` is "na escala das cotações ajustadas por desdobramentos,
//!   grupamentos e bonificações (`close` do histórico)"). Every request therefore asks
//!   for `includeRaw=true` (Pro plan), which adds the as-traded `rawOpen/rawHigh/rawLow/
//!   rawClose` (daily bars) and the declared cash amount `rawRate`:
//!   * a bar carrying all four `raw*` fields is emitted from them as-is;
//!   * otherwise its raw prices are **reconstructed** as `adjusted × cumulative share
//!     factor` of the share-ratio events in the same response whose ex-date is strictly
//!     after the bar's (UTC) day, and [`BrapiOutput::bar_basis`] says so;
//!   * a cash event with `rawRate` carries it unchanged as `cash_amount`; without it the
//!     amount is `rate × cumulative share factor` of the events whose ex-date is on or
//!     after its own, and the event is listed in [`BrapiOutput::derived_cash_amounts`]
//!     (provenance: the event type has no such field).
//!
//!   This keeps `sentinel_core::corporate_actions` consistent: it builds the
//!   total-return factor `1 - cash / previous raw close` over raw prices, so a
//!   split-adjusted `rate` would re-express pre-split dividends a second time.
//!   `adjustedClose` (also dividend-adjusted) is never read. `volume` is kept as reported.
//! * **`includeRaw` refusal:** a plan without it answers HTTP 400/403; the request is
//!   sent once more without the parameter and `includeRaw` is not asked again for
//!   [`RAW_REFUSED_TTL_SECS`] (each attempt is billed against the monthly budget).
//! * **Corporate actions:** `dividendsData` is split into [`CorporateActionEvent`]s,
//!   stored apart from prices:
//!   * `cashDividends` -> `Dividend` (labels `DIVIDENDO`, `RENDIMENTO`) or `Jcp`
//!     (`JRS CAP PROPRIO` / `JUROS` / `JCP`); other cash labels (capital returns) are skipped.
//!   * `stockDividends` -> `Split` (`DESDOBRAMENTO`), `ReverseSplit` (`GRUPAMENTO`) or
//!     `Bonus` (`BONIFICACAO`). brapi documents `factor` as the new:old share ratio
//!     ("2 em um desdobramento de 2 para 1"), so a reverse split is `0.1` (1 new per 10
//!     old) and a 5% bonus is `1.05`. A `GRUPAMENTO` factor above 1 is still read as old
//!     shares per new (legacy form). The same new-per-old ratios drive the raw
//!     reconstruction above.
//!   * `ex_date` = the vendor ex-date when present (`exDate` / `exDividendDate`), with
//!     or without `lastDatePrior`; only when it is absent is it derived as the next **B3
//!     trading session** after `lastDatePrior` (deterministic calendar in
//!     [`crate::official::b3_cotahist::calendar`]; never "next weekday").
//!     `record_date` = `lastDatePrior` (data com) when present, otherwise `None`. An
//!     action with **neither** date cannot be placed in time: it is dropped, logged and
//!     counted in [`BrapiOutput::undated_actions_dropped`].
//!   * `known_at` = the start of the day after `approvedOn` in `America/Sao_Paulo`
//!     (date-only field, Rule D3, SPEC-0028 §4.4.7); when it is missing, the
//!     **first-capture instant** of the injectable [`Clock`] (Amendment A3), never the
//!     caller's `as_of_date`. Events whose `known_at` is after the request's
//!     `as_of_date` are dropped (no look-ahead).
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

pub mod funds;

pub mod mfx;

pub mod v2;

pub mod derivs;
pub mod fundamentals;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    bar_known_at_ns, BarClock, CoreError, CorporateActionEvent, CorporateActionKind, CurrencyCode,
    DataHubTopic, DataProvider, EntityResolver, Figi, FreshnessBadge, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, RequestBudget, SecretString};
use crate::manifest::{parse_manifest, BRAPI_TOML};
use crate::official::b3_cotahist::calendar::next_trading_session_after;
use crate::official::clock::{system_clock, Clock};
use crate::official::common::{
    date_known_at, date_to_ns, parse_iso_date, provider_id, resolve_figi, sao_paulo,
    timestamp_date, NANOS_PER_DAY,
};

const PROVIDER: &str = "brapi";
/// Quote endpoint root.
pub const DEFAULT_BASE_URL: &str = "https://brapi.dev/api/quote";
/// Brapi Pro monthly request allowance.
pub const PRO_MONTHLY_BUDGET: u64 = 500_000;
/// After brapi refuses `includeRaw` (HTTP 400/403), it is not requested again for this
/// long (the plan rarely changes within hours; every refused attempt costs budget).
pub const RAW_REFUSED_TTL_SECS: i64 = 6 * 3_600;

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
    /// Whether this body answers a request that carried `includeRaw=true`.
    pub include_raw: bool,
}

/// Where the prices of [`BrapiOutput::bars`] come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarBasis {
    /// Every kept bar came from brapi's as-traded `raw*` fields (or no bar was kept).
    VendorRaw,
    /// At least one bar had no `raw*` fields: its raw prices were reconstructed as the
    /// adjusted prices times the cumulative share factor of later events.
    ReconstructedFromAdjusted,
}

/// A cash event whose unadjusted amount was derived because `rawRate` was absent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DerivedCashAmount {
    /// Ex-date of the event (matches the emitted [`CorporateActionEvent`]).
    pub ex_date: Date,
    /// `Dividend` or `Jcp`.
    pub kind: CorporateActionKind,
    /// brapi's split-adjusted `rate`.
    pub vendor_rate: f64,
    /// Cumulative new-per-old share factor of the events on or after the ex-date.
    pub share_factor: f64,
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
    /// Provenance of the bar prices.
    pub bar_basis: BarBasis,
    /// Cash events emitted without `rawRate` (amount = `rate × share_factor`).
    pub derived_cash_amounts: Vec<DerivedCashAmount>,
    /// `true` when this answer came from the retry without `includeRaw`, or when
    /// `includeRaw` was skipped because brapi refused it recently.
    pub include_raw_refused: bool,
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

// `adjustedClose` is deliberately not modelled (Rule D3). `open..close` are in the
// adjusted scale; `raw*` (includeRaw, daily bars) are as traded.
#[derive(Deserialize)]
struct BarRow {
    date: i64,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    #[serde(default, rename = "rawOpen")]
    raw_open: Option<f64>,
    #[serde(default, rename = "rawHigh")]
    raw_high: Option<f64>,
    #[serde(default, rename = "rawLow")]
    raw_low: Option<f64>,
    #[serde(default, rename = "rawClose")]
    raw_close: Option<f64>,
}

impl BarRow {
    /// As-traded OHLC when brapi sent all four finite `raw*` fields.
    fn raw_ohlc(&self) -> Option<(f64, f64, f64, f64)> {
        match (self.raw_open, self.raw_high, self.raw_low, self.raw_close) {
            (Some(o), Some(h), Some(l), Some(c)) if [o, h, l, c].iter().all(|v| v.is_finite()) => {
                Some((o, h, l, c))
            }
            _ => None,
        }
    }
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
    /// Split-adjusted amount (scale of brapi's adjusted `close`).
    rate: f64,
    /// Declared amount, in the scale of the unadjusted prices (`includeRaw=true`).
    #[serde(default, rename = "rawRate")]
    raw_rate: Option<f64>,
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
    /// Until when `includeRaw` is not requested (set by a 400/403 refusal).
    raw_refused_until: Arc<Mutex<Option<Timestamp>>>,
}

/// Share-ratio event of a response: ex-date (and its UTC epoch day) and the number of
/// new shares per old share.
#[derive(Debug, Clone, Copy)]
struct ShareStep {
    ex_day: i64,
    ratio: f64,
}

/// `(kind, (ratio_numerator, ratio_denominator))` of a `stockDividends` row, with the
/// ratio expressed as new shares per old share (`None` = not a share-count event).
fn share_event(label: Option<&str>, factor: f64) -> Option<(CorporateActionKind, (f64, f64))> {
    if !(factor.is_finite() && factor > 0.0) {
        return None;
    }
    let label = label.unwrap_or("").to_ascii_uppercase();
    if label.contains("DESDOBRAMENTO") {
        Some((CorporateActionKind::Split, (factor, 1.0)))
    } else if label.contains("GRUPAMENTO") {
        // brapi: new:old ratio (0.1 = 1 new per 10 old). Legacy `10` = 10 old per new.
        if factor < 1.0 {
            Some((CorporateActionKind::ReverseSplit, (factor, 1.0)))
        } else {
            Some((CorporateActionKind::ReverseSplit, (1.0, factor)))
        }
    } else if label.contains("BONIFICACAO") || label.contains("BONIFICAÇÃO") {
        // brapi: new:old ratio (1.05 = a 5% bonus issue).
        Some((CorporateActionKind::Bonus, (factor, 1.0)))
    } else {
        None
    }
}

/// Product of the new-per-old ratios of the steps whose ex epoch-day satisfies `keep`.
fn cumulative_factor(steps: &[ShareStep], keep: impl Fn(i64) -> bool) -> f64 {
    steps
        .iter()
        .filter(|s| keep(s.ex_day))
        .map(|s| s.ratio)
        .product()
}

/// Day1 label of a vendor epoch (nanoseconds): `00:00:00Z` of its `America/Sao_Paulo` civil
/// date, and whether its São Paulo wall-clock time is outside `{00:00, 10:00}`.
///
/// Fails closed with [`ProviderError::Parse`] when the UTC civil date differs from the São
/// Paulo one (an epoch in 21:00-23:59 BRT would label the previous day, so the bar would
/// look knowable a day early; Rule D3).
fn daily_label(vendor_ns: i64) -> Result<(i64, bool), ProviderError> {
    let bad = |what: &str| ProviderError::parse(PROVIDER, format!("daily bar epoch {what}"));
    let instant =
        Timestamp::from_nanosecond(i128::from(vendor_ns)).map_err(|_| bad("out of range"))?;
    let local = instant.to_zoned_datetime(sao_paulo()?.clone());
    let sp_date = local.date();
    if instant.to_zoned_datetime(jiff::tz::TimeZone::UTC).date() != sp_date {
        return Err(bad(
            "falls on a different civil day in UTC and America/Sao_Paulo",
        ));
    }
    let time = local.time();
    let on_grid = matches!(time.hour(), 0 | 10)
        && time.minute() == 0
        && time.second() == 0
        && time.subsec_nanosecond() == 0;
    Ok((date_to_ns(sp_date)?, !on_grid))
}

fn epoch_day(date: Date) -> Result<i64, ProviderError> {
    Ok(date_to_ns(date)?.div_euclid(NANOS_PER_DAY))
}

/// Every datable share-ratio event of the response, whatever its `known_at`: brapi's
/// adjusted values were restated by all of them at capture time.
fn share_steps(d: Option<&DividendsData>) -> Result<Vec<ShareStep>, ProviderError> {
    let Some(d) = d else { return Ok(Vec::new()) };
    let mut steps = Vec::with_capacity(d.stock.len());
    for s in &d.stock {
        let Some((_, (num, den))) = share_event(s.label.as_deref(), s.factor) else {
            continue;
        };
        let data_com = s
            .last_date_prior
            .as_deref()
            .map(|v| parse_iso_date(PROVIDER, v))
            .transpose()?;
        if let Some(ex) = event_ex_date(s.ex_date.as_deref(), data_com)? {
            steps.push(ShareStep {
                ex_day: epoch_day(ex)?,
                ratio: num / den,
            });
        }
    }
    Ok(steps)
}

/// Ex-date of a row: the vendor's when present, else the next B3 session after
/// `lastDatePrior` (Amendment A3). `None` when neither date exists.
fn event_ex_date(
    vendor_ex: Option<&str>,
    data_com: Option<Date>,
) -> Result<Option<Date>, ProviderError> {
    match (vendor_ex, data_com) {
        (Some(e), _) => Ok(Some(parse_iso_date(PROVIDER, e)?)),
        (None, Some(dc)) => Ok(Some(next_trading_session_after(dc)?)),
        (None, None) => Ok(None),
    }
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
            raw_refused_until: Arc::new(Mutex::new(None)),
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
        *self
            .raw_refused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self
    }

    fn raw_refused_recently(&self) -> bool {
        let now = self.clock.now();
        self.raw_refused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|until| now < until)
    }

    fn mark_raw_refused(&self) {
        let until = self
            .clock
            .now()
            .checked_add(jiff::SignedDuration::from_secs(RAW_REFUSED_TTL_SECS))
            .ok();
        *self
            .raw_refused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = until;
    }

    fn quote_request(
        &self,
        query: &BrapiQuery,
        include_raw: bool,
    ) -> Result<GatewayRequest, ProviderError> {
        let url = format!(
            "{}/{}",
            self.config.base_url.trim_end_matches('/'),
            query.symbol
        );
        let mut request = GatewayRequest::new(PROVIDER, &url)?
            .with_query("range", query.range)
            .with_query("interval", query.interval.as_param())
            .with_query("dividends", "true");
        if include_raw {
            request = request.with_query("includeRaw", "true");
        }
        Ok(request
            .with_auth(Auth::Bearer(self.token.clone()))
            .with_budget(Arc::clone(&self.budget) as Arc<dyn RequestBudget>))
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

        let steps = share_steps(row.dividends.as_ref())?;
        let mut bars = Vec::with_capacity(row.historical.len());
        let mut reconstructed = false;
        let daily_clock = BarClock::Daily {
            exchange_tz: Some(sao_paulo()?.clone()),
        };
        let mut unusual_daily_epochs: u64 = 0;
        let mut daily_labels = std::collections::HashSet::<i64>::new();
        for b in &row.historical {
            let vendor_ns = b
                .date
                .checked_mul(1_000_000_000)
                .ok_or_else(|| ProviderError::parse(PROVIDER, "bar epoch out of range"))?;
            // Day1: the label is `00:00Z` of the São Paulo trade date of the vendor epoch
            // (SPEC-0006 A4 F-BR; D3). Min5 keeps the vendor epoch (the bar start).
            let ts_ns = match q.interval {
                BrapiInterval::Min5 => vendor_ns,
                BrapiInterval::Day1 => {
                    let (label_ns, unusual) = daily_label(vendor_ns)?;
                    // Two vendor epochs of one trade date (03:00Z and 13:00Z styles mixed)
                    // would store two bars under one label: fail closed, no values logged.
                    if !daily_labels.insert(label_ns) {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "daily bar label repeated within one payload",
                        ));
                    }
                    unusual_daily_epochs += u64::from(unusual);
                    label_ns
                }
            };
            let (open, high, low, close, adjusted_scale) = if let Some((o, h, l, c)) = b.raw_ohlc()
            {
                (o, h, l, c, false)
            } else {
                let (Some(open), Some(high), Some(low), Some(close)) =
                    (b.open, b.high, b.low, b.close)
                else {
                    continue; // no-trade rows carry nulls
                };
                // Adjusted scale -> as traded: undo every share event after this day.
                let bar_day = ts_ns.div_euclid(NANOS_PER_DAY);
                let f = cumulative_factor(&steps, |ex| ex > bar_day);
                (open * f, high * f, low * f, close * f, true)
            };
            let bar = RawOhlcvBar {
                timestamp_ns: ts_ns,
                open,
                high,
                low,
                close,
                volume: b.volume.unwrap_or(0.0),
            };
            let visible_ns = match q.interval {
                // An intraday bar is knowable at its end, not its open.
                BrapiInterval::Min5 => i128::from(
                    bar_known_at_ns(&bar, &BarClock::Intraday { interval_secs: 300 })
                        .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?,
                ),
                // An EOD bar is knowable at the next São Paulo midnight (D3).
                BrapiInterval::Day1 => i128::from(
                    bar_known_at_ns(&bar, &daily_clock)
                        .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?,
                ),
            };
            if visible_ns > as_of_ns
                || start_ns.is_some_and(|s| ts_ns < s)
                || end_ns.is_some_and(|e| i128::from(ts_ns) > e)
            {
                continue;
            }
            // The basis counts kept bars only (`BarBasis::VendorRaw` = every kept bar).
            reconstructed |= adjusted_scale;
            bars.push(bar);
        }
        if unusual_daily_epochs > 0 {
            // Warning only until a real-payload fixture backs the wall-clock set (F-BR).
            tracing::warn!(
                provider = PROVIDER,
                brapi_unusual_daily_epoch = unusual_daily_epochs,
                "daily bar epochs outside the expected São Paulo wall-clock times"
            );
        }
        bars.sort_by_key(|b| b.timestamp_ns);

        let currency = CurrencyCode::parse(row.currency.as_deref().unwrap_or("BRL"))?;
        let actions = match &row.dividends {
            Some(d) => {
                self.corporate_actions(&q.figi, &currency, d, &steps, q.as_of, raw.captured_at)?
            }
            None => ActionSet::default(),
        };
        Ok(BrapiOutput {
            figi: q.figi.clone(),
            bars,
            corporate_actions: actions.events,
            freshness: q.interval.badge(),
            undated_actions_dropped: actions.undated,
            bar_basis: if reconstructed {
                BarBasis::ReconstructedFromAdjusted
            } else {
                BarBasis::VendorRaw
            },
            derived_cash_amounts: actions.derived,
            include_raw_refused: !raw.include_raw,
        })
    }

    /// Corporate actions visible at `as_of`, the undatable ones dropped, and the cash
    /// amounts derived without `rawRate`.
    fn corporate_actions(
        &self,
        figi: &Figi,
        currency: &CurrencyCode,
        d: &DividendsData,
        steps: &[ShareStep],
        as_of: Timestamp,
        captured_at: Timestamp,
    ) -> Result<ActionSet, ProviderError> {
        let mut set = ActionSet::default();
        let mut push = |kind: CorporateActionKind,
                        last_prior: &Option<String>,
                        vendor_ex: &Option<String>,
                        approved: &Option<String>,
                        pay: Option<Date>,
                        ratio: (f64, f64),
                        cash: Option<CashAmount>|
         -> Result<(), ProviderError> {
            // `lastDatePrior` (data com) is optional: it becomes the record date when
            // present and is only *required* to derive a missing ex-date.
            let data_com = last_prior
                .as_deref()
                .map(|s| parse_iso_date(PROVIDER, s))
                .transpose()?;
            // Vendor ex-date wins; otherwise the next B3 trading session (A3).
            let Some(ex_date) = event_ex_date(vendor_ex.as_deref(), data_com)? else {
                set.undated += 1;
                tracing::warn!(
                    provider = PROVIDER,
                    kind = ?kind,
                    "corporate action without exDate or lastDatePrior dropped (undatable)"
                );
                return Ok(());
            };
            // `approvedOn` is a date-only vendor field: start of the next day in
            // America/Sao_Paulo (D3, SPEC-0028 §4.4.7); without it, first capture (A3).
            let known_at = match approved {
                Some(a) => date_known_at(parse_iso_date(PROVIDER, a)?, sao_paulo()?)?,
                None => captured_at,
            };
            if known_at > as_of {
                return Ok(());
            }
            // Unadjusted amount (P-01): `rawRate` as declared, otherwise brapi's
            // split-adjusted `rate` restated by the share events on/after the ex-date.
            let cash_amount = match cash {
                None => None,
                Some(CashAmount { raw: Some(raw), .. }) => Some(raw),
                Some(CashAmount { rate, raw: None }) => {
                    let ex_day = epoch_day(ex_date)?;
                    let share_factor = cumulative_factor(steps, |ex| ex >= ex_day);
                    set.derived.push(DerivedCashAmount {
                        ex_date,
                        kind,
                        vendor_rate: rate,
                        share_factor,
                    });
                    Some(rate * share_factor)
                }
            };
            set.events.push(CorporateActionEvent {
                figi: figi.clone(),
                kind,
                ex_date,
                record_date: data_com,
                pay_date: pay,
                known_at,
                ratio_numerator: ratio.0,
                ratio_denominator: ratio.1,
                cash_amount,
                currency: currency.clone(),
                source_provider: self.id.clone(),
            });
            Ok(())
        };
        for c in &d.cash {
            let label = c.label.as_deref().unwrap_or("").to_ascii_uppercase();
            let kind = if label.contains("JUROS")
                || label.contains("JCP")
                || label.contains("CAP PROPRIO")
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
            let amount = CashAmount {
                rate: c.rate,
                raw: c.raw_rate.filter(|r| r.is_finite()),
            };
            push(
                kind,
                &c.last_date_prior,
                &c.ex_date,
                &c.approved_on,
                pay,
                (1.0, 1.0),
                Some(amount),
            )?;
        }
        for s in &d.stock {
            let Some((kind, ratio)) = share_event(s.label.as_deref(), s.factor) else {
                continue;
            };
            push(
                kind,
                &s.last_date_prior,
                &s.ex_date,
                &s.approved_on,
                None,
                ratio,
                None,
            )?;
        }
        set.events.sort_by_key(|e| (e.ex_date, e.known_at));
        set.derived.sort_by_key(|e| e.ex_date);
        Ok(set)
    }
}

/// Cash amount of a `cashDividends` row: brapi's adjusted `rate` and, with
/// `includeRaw`, the declared `rawRate`.
#[derive(Clone, Copy)]
struct CashAmount {
    rate: f64,
    raw: Option<f64>,
}

#[derive(Default)]
struct ActionSet {
    events: Vec<CorporateActionEvent>,
    undated: usize,
    derived: Vec<DerivedCashAmount>,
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
        let mut include_raw = !self.raw_refused_recently();
        let first = self
            .gateway
            .get(&self.quote_request(query, include_raw)?)
            .await;
        let resp = match first {
            Ok(resp) => resp,
            // A plan without `includeRaw` (Pro) refuses it: ask once more without it.
            Err(ProviderError::Status {
                status: 400 | 403, ..
            }) if include_raw => {
                tracing::warn!(
                    provider = PROVIDER,
                    "includeRaw refused (HTTP 400/403); retrying once without it"
                );
                self.mark_raw_refused();
                include_raw = false;
                self.gateway.get(&self.quote_request(query, false)?).await?
            }
            Err(e) => return Err(e.into()),
        };
        Ok(BrapiPayload {
            body: resp.body,
            query: query.clone(),
            captured_at: self.clock.now(),
            include_raw,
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
