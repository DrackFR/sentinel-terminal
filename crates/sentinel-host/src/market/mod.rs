//! Market monitors served by the host (SPEC-0021 Amendments A2 and A3): the `WEI` world
//! equity indices and the `GLCO` commodities snapshots behind the Desktop-only
//! `market.index_snapshot` op (one [`MarketService`] per universe), the `MOST` / `IMAP`
//! screener monitors ([`screener`]) and the `GRID` mini-chart bars ([`bars`]).
//!
//! Rule S4: the host owns the data. The snapshot lives in memory only (display
//! references, never a job, never persisted). A request is answered from the cache at
//! once; when a piece is due a background refresh is spawned (never two at a time), and
//! a cold cache waits a bounded moment for the first batch.
//!
//! Sources, per index:
//! * personal-use sources **on** (host.toml): Yahoo for every index: one batched
//!   `/v7/finance/quote` every 60 s, a 5-day 15-minute chart every 5 min (the two-session
//!   sparkline) and a 2-year daily chart every 6 h or on a new UTC day (previous close
//!   and the YTD / 5D / 1M / 3M / 1Y bases). Every Yahoo request goes through the
//!   provider's registry gateway (its limiter, breaker and fetch gate).
//! * personal-use sources **off**, or a Yahoo failure: the keyed FRED EOD close for the
//!   indices FRED carries (S&P 500, Dow, Nasdaq-100), hourly; everything else is
//!   `unavailable` with `NO_SOURCE`.
//!
//! Rule D3: every piece carries its capture time (`known_at`; the sources publish no
//! announcement time) and a piece captured after the request's `as_of` is withheld.

pub mod allq;
pub mod bars;
pub mod board;
pub mod catalog;
pub mod cb;
pub mod cb_calendar;
pub mod crypto;
pub mod equity;
pub mod events;
pub mod funds;
pub mod fx;
pub mod intraday;
pub(crate) mod keyed;
pub mod news;
pub mod news_security;
pub mod options;
pub mod perp;
pub mod prediction;
pub mod rates;
pub mod screener;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::provider::DataProvider;
use sentinel_core::shp1::{
    IndexRowState, IndexSnapshotReq, IndexSnapshotResp, IndexSnapshotRowDto, SparkPointDto,
    MAX_SPARK_POINTS, MISSING_CREDENTIAL, NO_SOURCE, STORAGE, VAULT_LOCKED,
};
use sentinel_core::{ProviderId, SeriesId};
use sentinel_providers::official::fred_alfred::{
    parse_observations, FredAlfred, FredQuery, FRED_TZ,
};
use sentinel_providers::personal::yahoo::{
    Yahoo, YahooBatchQuote, YahooDailyRange, YahooIntradayInterval, YahooIntradayOutput,
    YahooIntradayRange,
};
use sentinel_providers::{HttpGateway, SecretString};
use tokio::sync::watch;

use crate::clock::{rfc3339, HostClock};
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::{extract_error_code, provider_error_code};
use crate::vault::VaultHost;
use catalog::IndexSpec;

/// Provider id of the personal-use source.
const YAHOO: &str = "yahoo";
/// A piece exists but was captured after the request's knowledge cutoff (Rule D3).
pub const NOT_KNOWN_AS_OF: &str = "NOT_KNOWN_AS_OF";
/// Batched quote cadence.
const QUOTE_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// Intraday sparkline cadence.
const INTRADAY_EVERY: SignedDuration = SignedDuration::from_secs(5 * 60);
/// Daily reference cadence (also refreshed on a new UTC day).
const DAILY_EVERY: SignedDuration = SignedDuration::from_hours(6);
/// FRED EOD cadence.
const FRED_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// Retry of a FRED key lookup that found no key or a locked vault (local, no network).
const FRED_CREDENTIAL_RETRY: SignedDuration = SignedDuration::from_secs(15);
/// FRED observation window (covers the 1Y and YTD bases).
const FRED_WINDOW_DAYS: i64 = 420;
/// How long a cold request waits for the first batch.
const COLD_WAIT: Duration = Duration::from_secs(6);
/// Daily log returns of the `Vol 30D` column.
const VOL_RETURNS: usize = 30;
/// Daily closes of a `1d` sparkline.
const DAILY_SPARK_POINTS: usize = 22;

/// One captured quote (batch row or chart meta).
#[derive(Debug, Clone)]
struct Quote {
    price: f64,
    price_at: Option<Timestamp>,
    session_date: Option<Date>,
    prev_close: Option<f64>,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    delay: Option<u32>,
    known_at: Timestamp,
}

impl Quote {
    fn from_batch(q: &YahooBatchQuote) -> Self {
        Self {
            price: q.price,
            price_at: q.price_time,
            session_date: q.session_date,
            prev_close: q.prev_close,
            open: q.open,
            high: q.day_high,
            low: q.day_low,
            delay: q.delay_minutes,
            known_at: q.known_at,
        }
    }
}

/// Intraday bars of one index: `(unix seconds, close, exchange-local date)`.
#[derive(Debug, Clone)]
struct Intraday {
    bars: Vec<(i64, f64, Date)>,
    meta_quote: Option<Quote>,
    known_at: Timestamp,
}

/// Daily closes of one index by exchange-local date.
#[derive(Debug, Clone)]
struct Daily {
    closes: Vec<(Date, f64)>,
    known_at: Timestamp,
}

/// One FRED observation (latest vintages kept, visibility checked per request).
#[derive(Debug, Clone)]
pub(super) struct FredPoint {
    pub(super) date: Date,
    pub(super) value: f64,
    pub(super) known_at: Timestamp,
    pub(super) realtime_end: Option<Timestamp>,
}

#[derive(Debug, Default)]
struct IndexCache {
    quote: Option<Quote>,
    intraday: Option<Intraday>,
    daily: Option<Daily>,
    /// Last Yahoo failure code of this index (cleared by a success).
    yahoo_error: Option<&'static str>,
    fred: Option<Vec<FredPoint>>,
    fred_error: Option<&'static str>,
}

#[derive(Debug, Default)]
struct Cache {
    rows: HashMap<&'static str, IndexCache>,
    refreshing: bool,
    next_quote: Option<Timestamp>,
    next_intraday: Option<Timestamp>,
    next_daily: Option<Timestamp>,
    daily_utc_date: Option<Date>,
    next_fred: Option<Timestamp>,
}

/// What a refresh fetches.
#[derive(Debug, Clone, Copy, Default)]
struct Due {
    quote: bool,
    intraday: bool,
    daily: bool,
    fred: bool,
}

impl Due {
    const fn any(self) -> bool {
        self.quote || self.intraday || self.daily || self.fred
    }
}

/// The `market.index_snapshot` service of one universe.
pub struct MarketService {
    universe: &'static str,
    specs: &'static [IndexSpec],
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    fred_gateway: Option<Arc<HttpGateway>>,
    vault: Arc<VaultHost>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for MarketService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarketService")
            .field("universe", &self.universe)
            .field("yahoo", &self.yahoo.is_some())
            .field("fred", &self.fred_gateway.is_some())
            .finish_non_exhaustive()
    }
}

impl MarketService {
    /// `yahoo` is `Some` only when personal-use sources are on; `fred_gateway` is the
    /// FRED/ALFRED registry gateway (the key is read from the vault per refresh).
    pub(crate) fn new(
        universe: &'static str,
        specs: &'static [IndexSpec],
        clock: Arc<dyn HostClock>,
        yahoo: Option<Arc<Yahoo>>,
        fred_gateway: Option<Arc<HttpGateway>>,
        vault: Arc<VaultHost>,
    ) -> Self {
        Self {
            universe,
            specs,
            clock,
            yahoo,
            fred_gateway,
            vault,
            cache: Mutex::new(Cache::default()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.progress.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Answers `market.index_snapshot`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn snapshot(
        self: &Arc<Self>,
        req: IndexSnapshotReq,
    ) -> Result<IndexSnapshotResp, (&'static str, &'static str)> {
        let as_of = req.validate().map_err(|_| {
            (
                sentinel_core::shp1::INVALID_ARGUMENT,
                "unsupported universe or bad as_of",
            )
        })?;
        let mut progress = self.progress.subscribe();
        let spawned = self.maybe_refresh();
        if spawned && self.is_cold() {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold() || !self.lock().refreshing {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let cache = self.lock();
        if req.universe != self.universe {
            return Err((
                sentinel_core::shp1::INVALID_ARGUMENT,
                "unsupported universe or bad as_of",
            ));
        }
        let rows = self
            .specs
            .iter()
            .map(|spec| self.row(spec, cache.rows.get(spec.id), as_of))
            .collect();
        Ok(IndexSnapshotResp {
            universe: self.universe.to_owned(),
            refreshing: cache.refreshing,
            rows,
        })
    }

    /// `true` while no index has a value yet and a source is enabled.
    fn is_cold(&self) -> bool {
        let cache = self.lock();
        cache.refreshing
            && !cache
                .rows
                .values()
                .any(|r| r.quote.is_some() || r.intraday.is_some() || r.fred.is_some())
    }

    /// Spawns a background refresh when a piece is due and none runs. Returns `true`
    /// when one was spawned.
    fn maybe_refresh(self: &Arc<Self>) -> bool {
        let now = self.clock.now();
        let due = {
            let mut cache = self.lock();
            if cache.refreshing {
                return false;
            }
            let due = self.due(&cache, now);
            if !due.any() {
                return false;
            }
            cache.refreshing = true;
            due
        };
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.refresh(due).await;
            this.lock().refreshing = false;
            this.bump();
        });
        true
    }

    fn due(&self, cache: &Cache, now: Timestamp) -> Due {
        let at = |next: Option<Timestamp>| next.is_none_or(|n| now >= n);
        let mut due = Due::default();
        if self.yahoo.is_some() {
            due.quote = at(cache.next_quote);
            due.intraday = at(cache.next_intraday);
            due.daily = at(cache.next_daily) || cache.daily_utc_date != Some(utc_date(now));
        }
        if self.fred_gateway.is_some() && self.fred_wanted(cache) {
            due.fred = at(cache.next_fred);
        }
        due
    }

    /// FRED serves when Yahoo is off, or when Yahoo failed an index FRED carries.
    fn fred_wanted(&self, cache: &Cache) -> bool {
        if self.yahoo.is_none() {
            return true;
        }
        self.specs.iter().filter(|s| s.fred.is_some()).any(|s| {
            cache
                .rows
                .get(s.id)
                .is_some_and(|r| r.yahoo_error.is_some() && r.quote.is_none())
        })
    }

    async fn refresh(&self, due: Due) {
        if let Some(yahoo) = &self.yahoo {
            if due.quote {
                self.refresh_quotes(yahoo).await;
                self.bump();
            }
            if due.intraday {
                self.refresh_intraday(yahoo).await;
                self.bump();
            }
            if due.daily {
                self.refresh_daily(yahoo).await;
                self.bump();
            }
        }
        // Re-check: a Yahoo failure in this refresh may call for the FRED fallback.
        let fred_due = due.fred || {
            let cache = self.lock();
            self.fred_gateway.is_some()
                && self.fred_wanted(&cache)
                && cache.next_fred.is_none_or(|n| self.clock.now() >= n)
        };
        if fred_due {
            if let Some(gateway) = &self.fred_gateway {
                self.refresh_fred(gateway).await;
            }
        }
    }

    async fn refresh_quotes(&self, yahoo: &Yahoo) {
        let symbols: Vec<&str> = self.specs.iter().filter_map(|s| s.yahoo).collect();
        let result = yahoo.fetch_quote_batch(&symbols).await;
        let now = self.clock.now();
        let mut cache = self.lock();
        cache.next_quote = Some(now + QUOTE_EVERY);
        match result {
            Ok(quotes) => {
                let by_symbol: HashMap<&str, &YahooBatchQuote> =
                    quotes.iter().map(|q| (q.symbol.as_str(), q)).collect();
                for spec in self.specs {
                    let Some(symbol) = spec.yahoo else { continue };
                    let row = cache.rows.entry(spec.id).or_default();
                    if let Some(q) = by_symbol.get(symbol) {
                        row.quote = Some(Quote::from_batch(q));
                        row.yahoo_error = None;
                    } else if row.intraday.is_none() {
                        row.yahoo_error = Some(sentinel_core::shp1::UPSTREAM);
                    }
                }
            }
            Err(e) => {
                let code = provider_error_code(&e);
                tracing::warn!(
                    code,
                    universe = self.universe,
                    "market: yahoo quote batch failed"
                );
                for spec in self.specs.iter().filter(|s| s.yahoo.is_some()) {
                    let row = cache.rows.entry(spec.id).or_default();
                    if row.quote.is_none() {
                        row.yahoo_error = Some(code);
                    }
                }
            }
        }
    }

    async fn refresh_intraday(&self, yahoo: &Yahoo) {
        let mut failures = 0usize;
        for spec in self.specs {
            let Some(symbol) = spec.yahoo else { continue };
            let result = yahoo
                .fetch_intraday(
                    symbol,
                    YahooIntradayInterval::Min15,
                    YahooIntradayRange::Day5,
                )
                .await;
            let mut cache = self.lock();
            let row = cache.rows.entry(spec.id).or_default();
            match result.map(|out| intraday_of(spec, &out)) {
                Ok(intraday) => {
                    row.intraday = Some(intraday);
                    row.yahoo_error = None;
                }
                Err(e) => {
                    failures += 1;
                    if row.quote.is_none() {
                        row.yahoo_error = Some(provider_error_code(&e));
                    }
                }
            }
        }
        if failures > 0 {
            tracing::warn!(
                failures,
                universe = self.universe,
                "market: yahoo intraday charts failed"
            );
        }
        self.lock().next_intraday = Some(self.clock.now() + INTRADAY_EVERY);
    }

    async fn refresh_daily(&self, yahoo: &Yahoo) {
        let mut failures = 0usize;
        for spec in self.specs {
            let Some(symbol) = spec.yahoo else { continue };
            let result = yahoo
                .fetch_daily_chart(symbol, YahooDailyRange::Year2)
                .await;
            let mut cache = self.lock();
            let row = cache.rows.entry(spec.id).or_default();
            match result {
                Ok(out) => row.daily = Some(daily_of(spec, &out)),
                Err(_) => failures += 1,
            }
        }
        if failures > 0 {
            tracing::warn!(
                failures,
                universe = self.universe,
                "market: yahoo daily charts failed"
            );
        }
        let now = self.clock.now();
        let mut cache = self.lock();
        cache.next_daily = Some(now + DAILY_EVERY);
        cache.daily_utc_date = Some(utc_date(now));
    }

    async fn refresh_fred(&self, gateway: &Arc<HttpGateway>) {
        let now = self.clock.now();
        let client = match self.fred_client(gateway).await {
            Ok(client) => client,
            Err(code) => {
                let mut cache = self.lock();
                let retry = if code == MISSING_CREDENTIAL || code == VAULT_LOCKED {
                    FRED_CREDENTIAL_RETRY
                } else {
                    FRED_EVERY
                };
                cache.next_fred = Some(now + retry);
                for spec in self.specs.iter().filter(|s| s.fred.is_some()) {
                    let row = cache.rows.entry(spec.id).or_default();
                    row.fred = None;
                    row.fred_error = Some(code);
                }
                return;
            }
        };
        let Ok(today) = now.in_tz(FRED_TZ).map(|z| z.date()) else {
            return;
        };
        let Ok(start) = today.checked_sub(FRED_WINDOW_DAYS.days()) else {
            return;
        };
        for spec in self.specs {
            let Some(fred_id) = spec.fred else { continue };
            let result = fetch_fred(&client, fred_id, start, today, now).await;
            let mut cache = self.lock();
            let row = cache.rows.entry(spec.id).or_default();
            match result {
                Ok(points) => {
                    row.fred = Some(points);
                    row.fred_error = None;
                }
                Err(code) => {
                    tracing::warn!(code, index = spec.id, "market: fred close failed");
                    row.fred_error = Some(code);
                }
            }
        }
        self.lock().next_fred = Some(self.clock.now() + FRED_EVERY);
    }

    /// A FRED connector with the BYOK key from the vault (Rule S5: the storage secret is
    /// dropped once the connector holds its copy).
    async fn fred_client(&self, gateway: &Arc<HttpGateway>) -> Result<FredAlfred, &'static str> {
        let pid = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
        let key = match self.vault.get_secret_internal(&pid, API_KEY).await {
            Ok(Some(key)) => key,
            Ok(None) => return Err(MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => return Err(VAULT_LOCKED),
            Err(_) => return Err(STORAGE),
        };
        let trimmed = key.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(MISSING_CREDENTIAL);
        }
        FredAlfred::new(Arc::clone(gateway), SecretString::new(trimmed))
            .map_err(|e| provider_error_code(&e))
    }

    /// One row at the knowledge cutoff `as_of`.
    fn row(
        &self,
        spec: &IndexSpec,
        cache: Option<&IndexCache>,
        as_of: Timestamp,
    ) -> IndexSnapshotRowDto {
        let empty = IndexCache::default();
        let cache = cache.unwrap_or(&empty);
        let fred_enabled = spec.fred.is_some() && self.fred_gateway.is_some();
        // An index the personal-use source does not carry falls through to FRED, else NO_SOURCE.
        if self.yahoo.is_some() && spec.yahoo.is_some() {
            if let Some(row) = yahoo_row(spec, cache, as_of) {
                return row;
            }
            if fred_enabled {
                if let Some(row) = fred_row(spec, cache, as_of) {
                    return row;
                }
            }
            let has_piece =
                cache.quote.is_some() || cache.intraday.is_some() || cache.daily.is_some();
            return match (has_piece, cache.yahoo_error) {
                (true, _) => unavailable(spec, NOT_KNOWN_AS_OF),
                (false, Some(code)) => unavailable(spec, code),
                (false, None) => pending(spec),
            };
        }
        if fred_enabled {
            if let Some(row) = fred_row(spec, cache, as_of) {
                return row;
            }
            return match (cache.fred.is_some(), cache.fred_error) {
                (_, Some(code)) => unavailable(spec, code),
                (true, None) => unavailable(spec, NOT_KNOWN_AS_OF),
                (false, None) => pending(spec),
            };
        }
        unavailable(spec, NO_SOURCE)
    }
}

pub(super) async fn fetch_fred(
    client: &FredAlfred,
    fred_id: &'static str,
    start: Date,
    today: Date,
    now: Timestamp,
) -> Result<Vec<FredPoint>, &'static str> {
    let pid = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
    let query = FredQuery {
        series_id: SeriesId::new(format!("fred.{fred_id}")).map_err(|_| STORAGE)?,
        fred_id: fred_id.to_owned(),
        observation_start: Some(start),
        observation_end: None,
        realtime_start: start,
        realtime_end: today,
        as_of: now,
    };
    let raw = client
        .extract_raw(&query)
        .await
        .map_err(|e| extract_error_code(&e))?;
    let mut points = Vec::new();
    for page in &raw.pages {
        let observations =
            parse_observations(page, &query, &pid).map_err(|e| provider_error_code(&e))?;
        points.extend(observations.into_iter().map(|o| FredPoint {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
            realtime_end: o.realtime_end,
        }));
    }
    Ok(points)
}

fn utc_date(now: Timestamp) -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(now).date()
}

fn local_date(tz: &jiff::tz::TimeZone, unix_secs: i64) -> Option<Date> {
    Timestamp::from_second(unix_secs)
        .ok()
        .map(|t| tz.to_datetime(t).date())
}

fn intraday_of(spec: &IndexSpec, out: &YahooIntradayOutput) -> Intraday {
    let tz = jiff::tz::TimeZone::get(spec.tz).unwrap_or(jiff::tz::TimeZone::UTC);
    let bars = out
        .bars
        .iter()
        .filter_map(|b| {
            let secs = b.timestamp_ns.div_euclid(1_000_000_000);
            local_date(&tz, secs).map(|d| (secs, b.close, d))
        })
        .collect();
    let meta_quote = out.meta.regular_market_price.map(|price| Quote {
        price,
        price_at: out.meta.regular_market_time,
        session_date: out.meta.regular_market_date,
        // The 5-day chart's `chartPreviousClose` is the close before the range, not the
        // previous session: the daily closes give the previous session instead.
        prev_close: None,
        open: None,
        high: out.meta.day_high,
        low: out.meta.day_low,
        delay: None,
        known_at: out.captured_at,
    });
    Intraday {
        bars,
        meta_quote,
        known_at: out.captured_at,
    }
}

fn daily_of(spec: &IndexSpec, out: &YahooIntradayOutput) -> Daily {
    let tz = jiff::tz::TimeZone::get(spec.tz).unwrap_or(jiff::tz::TimeZone::UTC);
    let mut by_date: BTreeMap<Date, f64> = BTreeMap::new();
    for bar in &out.bars {
        if let Some(date) = local_date(&tz, bar.timestamp_ns.div_euclid(1_000_000_000)) {
            by_date.insert(date, bar.close);
        }
    }
    Daily {
        closes: by_date.into_iter().collect(),
        known_at: out.captured_at,
    }
}

/// Reference closes of a session from closes sorted by date.
#[derive(Debug, Default, PartialEq)]
struct Bases {
    prev_close: Option<f64>,
    ytd_base: Option<f64>,
    close_5d: Option<f64>,
    close_1m: Option<f64>,
    close_3m: Option<f64>,
    close_1y: Option<f64>,
    vol_30d: Option<f64>,
    ma_50: Option<f64>,
    ma_200: Option<f64>,
}

/// Mean of the last `n` closes (`None` with fewer than `n`).
fn moving_average(closes: &[&(Date, f64)], n: usize) -> Option<f64> {
    let window = closes.get(closes.len().checked_sub(n)?..)?;
    let mean = window.iter().map(|(_, v)| *v).sum::<f64>() / n as f64;
    Some(mean).filter(|v| v.is_finite())
}

fn bases(closes: &[(Date, f64)], session: Date) -> Bases {
    let prior: Vec<&(Date, f64)> = closes.iter().filter(|(d, _)| *d < session).collect();
    let on_or_before = |cutoff: Option<Date>| {
        cutoff.and_then(|c| prior.iter().rev().find(|(d, _)| *d <= c).map(|(_, v)| *v))
    };
    Bases {
        prev_close: prior.last().map(|(_, v)| *v),
        ytd_base: prior
            .iter()
            .rev()
            .find(|(d, _)| d.year() < session.year())
            .map(|(_, v)| *v),
        close_5d: prior
            .len()
            .checked_sub(5)
            .and_then(|i| prior.get(i))
            .map(|(_, v)| *v),
        close_1m: on_or_before(session.checked_sub(1.month()).ok()),
        close_3m: on_or_before(session.checked_sub(3.months()).ok()),
        close_1y: on_or_before(session.checked_sub(1.year()).ok()),
        vol_30d: realized_vol(&prior, VOL_RETURNS),
        ma_50: moving_average(&prior, 50),
        ma_200: moving_average(&prior, 200),
    }
}

/// Annualized (`√252`) sample standard deviation of the last `n` daily log returns.
fn realized_vol(closes: &[&(Date, f64)], n: usize) -> Option<f64> {
    let window = closes.get(closes.len().checked_sub(n + 1)?..)?;
    let returns: Vec<f64> = window
        .windows(2)
        .filter(|w| w[0].1 > 0.0 && w[1].1 > 0.0)
        .map(|w| (w[1].1 / w[0].1).ln())
        .collect();
    if returns.len() != n || n < 2 {
        return None;
    }
    let len = returns.len() as f64;
    let mean = returns.iter().sum::<f64>() / len;
    let var = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (len - 1.0);
    Some((var * 252.0).sqrt()).filter(|v| v.is_finite())
}

fn base_row(spec: &IndexSpec, state: IndexRowState) -> IndexSnapshotRowDto {
    IndexSnapshotRowDto {
        index_id: spec.id.to_owned(),
        state,
        source: None,
        personal_use: false,
        reason: None,
        last: None,
        last_at: None,
        session_date: None,
        prev_close: None,
        open: None,
        day_high: None,
        day_low: None,
        ytd_base: None,
        close_5d: None,
        close_1m: None,
        close_3m: None,
        close_1y: None,
        vol_30d: None,
        ma_50: None,
        ma_200: None,
        delay_minutes: None,
        known_at: None,
        spark_interval: None,
        spark: Vec::new(),
    }
}

fn pending(spec: &IndexSpec) -> IndexSnapshotRowDto {
    base_row(spec, IndexRowState::Pending)
}

fn unavailable(spec: &IndexSpec, reason: &str) -> IndexSnapshotRowDto {
    let mut row = base_row(spec, IndexRowState::Unavailable);
    row.reason = Some(reason.to_owned());
    row
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

/// The Yahoo row visible at `as_of`, if any piece is.
fn yahoo_row(
    spec: &IndexSpec,
    cache: &IndexCache,
    as_of: Timestamp,
) -> Option<IndexSnapshotRowDto> {
    let intraday = cache.intraday.as_ref().filter(|p| p.known_at <= as_of);
    let daily = cache.daily.as_ref().filter(|p| p.known_at <= as_of);
    let quote = cache
        .quote
        .as_ref()
        .filter(|q| q.known_at <= as_of)
        .or_else(|| intraday.and_then(|p| p.meta_quote.as_ref()))
        .filter(|q| q.price.is_finite())?;
    let session = quote
        .session_date
        .or_else(|| daily.and_then(|d| d.closes.last().map(|(date, _)| *date)))?;
    let b = daily.map(|d| bases(&d.closes, session)).unwrap_or_default();
    let mut row = base_row(spec, IndexRowState::Live);
    row.source = Some(YAHOO.to_owned());
    row.personal_use = true;
    row.last = Some(quote.price);
    row.last_at = quote.price_at.map(rfc3339);
    row.session_date = Some(session.to_string());
    row.prev_close = finite(quote.prev_close.or(b.prev_close));
    row.open = finite(quote.open);
    row.day_high = finite(quote.high);
    row.day_low = finite(quote.low);
    row.ytd_base = b.ytd_base;
    row.close_5d = b.close_5d;
    row.close_1m = b.close_1m;
    row.close_3m = b.close_3m;
    row.close_1y = b.close_1y;
    row.vol_30d = b.vol_30d;
    row.ma_50 = b.ma_50;
    row.ma_200 = b.ma_200;
    row.delay_minutes = quote.delay;
    row.known_at = Some(rfc3339(quote.known_at));
    if let Some(p) = intraday.filter(|p| !p.bars.is_empty()) {
        let mut dates: Vec<Date> = p.bars.iter().map(|(_, _, d)| *d).collect();
        dates.dedup();
        let keep = &dates[dates.len().saturating_sub(2)..];
        let as_of_secs = as_of.as_second();
        let spark: Vec<SparkPointDto> = p
            .bars
            .iter()
            .filter(|(at, _, d)| keep.contains(d) && *at <= as_of_secs)
            .map(|(at, close, _)| SparkPointDto {
                at: *at,
                close: *close,
            })
            .collect();
        row.spark = tail(spark, MAX_SPARK_POINTS);
        row.spark_interval = Some("15m".to_owned());
    } else if let Some(d) = daily {
        row.spark = daily_spark(d.closes.iter().filter(|(date, _)| *date <= session));
        row.spark_interval = Some("1d".to_owned());
    }
    Some(row)
}

/// The FRED EOD row visible at `as_of`, if any observation is.
fn fred_row(spec: &IndexSpec, cache: &IndexCache, as_of: Timestamp) -> Option<IndexSnapshotRowDto> {
    let points = cache.fred.as_ref()?;
    // Latest visible vintage per observation date.
    let mut by_date: BTreeMap<Date, &FredPoint> = BTreeMap::new();
    for p in points {
        let visible = p.known_at <= as_of && p.realtime_end.is_none_or(|end| as_of < end);
        if !visible || !p.value.is_finite() {
            continue;
        }
        match by_date.get(&p.date) {
            Some(seen) if seen.known_at >= p.known_at => {}
            _ => {
                by_date.insert(p.date, p);
            }
        }
    }
    let (&session, last) = by_date.iter().next_back()?;
    let closes: Vec<(Date, f64)> = by_date.iter().map(|(d, p)| (*d, p.value)).collect();
    let b = bases(&closes, session);
    let mut row = base_row(spec, IndexRowState::Eod);
    row.source = Some(FRED_ALFRED.to_owned());
    row.last = Some(last.value);
    row.session_date = Some(session.to_string());
    row.prev_close = b.prev_close;
    row.ytd_base = b.ytd_base;
    row.close_5d = b.close_5d;
    row.close_1m = b.close_1m;
    row.close_3m = b.close_3m;
    row.close_1y = b.close_1y;
    row.vol_30d = b.vol_30d;
    row.ma_50 = b.ma_50;
    row.ma_200 = b.ma_200;
    row.known_at = Some(rfc3339(last.known_at));
    row.spark = daily_spark(closes.iter());
    row.spark_interval = Some("1d".to_owned());
    Some(row)
}

fn daily_spark<'a>(closes: impl Iterator<Item = &'a (Date, f64)>) -> Vec<SparkPointDto> {
    let points: Vec<SparkPointDto> = closes
        .filter_map(|(date, close)| {
            let at = date.in_tz("UTC").ok()?.timestamp().as_second();
            Some(SparkPointDto { at, close: *close })
        })
        .collect();
    tail(points, DAILY_SPARK_POINTS)
}

fn tail<T>(mut v: Vec<T>, n: usize) -> Vec<T> {
    let cut = v.len().saturating_sub(n);
    v.drain(..cut);
    v
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn bases_take_prior_sessions_only() {
        let closes = vec![
            (d(2025, 12, 8), 100.0),
            (d(2025, 12, 31), 110.0),
            (d(2026, 9, 8), 120.0),
            (d(2026, 11, 6), 125.0),
            (d(2026, 12, 1), 130.0),
            (d(2026, 12, 2), 131.0),
            (d(2026, 12, 3), 132.0),
            (d(2026, 12, 4), 133.0),
            (d(2026, 12, 7), 134.0),
            (d(2026, 12, 8), 135.0), // the session itself (partial bar)
        ];
        let b = bases(&closes, d(2026, 12, 8));
        assert_eq!(b.prev_close, Some(134.0));
        assert_eq!(b.ytd_base, Some(110.0));
        assert_eq!(b.close_5d, Some(130.0));
        assert_eq!(b.close_1m, Some(125.0));
        assert_eq!(b.close_3m, Some(120.0));
        assert_eq!(b.close_1y, Some(100.0));
        assert_eq!(b.vol_30d, None, "fewer than 31 prior closes");
        assert_eq!(bases(&[], d(2026, 12, 8)), Bases::default());
    }

    #[test]
    fn realized_vol_annualizes_thirty_log_returns() {
        // Alternating ±1% moves: every log return has the same magnitude.
        let mut closes = Vec::new();
        let mut px = 100.0;
        let mut day = d(2026, 1, 1);
        for i in 0..31 {
            closes.push((day, px));
            px *= if i % 2 == 0 { 1.01 } else { 1.0 / 1.01 };
            day = day.tomorrow().unwrap();
        }
        let refs: Vec<&(Date, f64)> = closes.iter().collect();
        let vol = realized_vol(&refs, 30).unwrap();
        let r = 1.01f64.ln();
        // Mean 0 over an even count; sample variance = 30 r² / 29.
        let expected = (30.0 * r * r / 29.0 * 252.0).sqrt();
        assert!((vol - expected).abs() < 1e-12, "{vol} vs {expected}");
        assert_eq!(realized_vol(&refs[1..], 30), None);
    }
}
