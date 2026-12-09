//! The `CRYP` crypto monitor behind the Desktop-only `market.crypto_snapshot` op
//! (SPEC-0021 Amendment A3).
//!
//! Free, public, keyless venue REST data (SPEC-0007 venues), polled through each
//! venue's registry gateway (limiter, breaker, fetch gate) and kept in memory only
//! (display references, never persisted):
//! * every 15 s: Binance `premiumIndex` (spot index of the coins, mark and funding of
//!   the perpetuals) and Hyperliquid `metaAndAssetCtxs` (mark, oracle, hourly funding,
//!   open interest);
//! * every 60 s: Binance open interest of the listed perpetuals;
//! * every 5 min: 15-minute bars of the last five UTC days (index klines for coins,
//!   mark klines / candles for perpetuals): the sparkline, the 24 h high/low and the
//!   close 24 h ago;
//! * every 6 h and on a new UTC day: daily bars since the previous 1 January (UTC-day
//!   open, previous UTC-day close, and the daily closes the widget chains into the
//!   equal-weight "Sentinel Crypto 10" index);
//! * hourly: Binance `fundingInfo` (funding intervals other than 8 h).
//!
//! Rule D3: every piece carries its capture time (`known_at`); a piece captured after
//! the request's `as_of` is withheld (`NOT_KNOWN_AS_OF`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::shp1::{
    CryptoRowDto, CryptoRowKind, CryptoSnapshotReq, CryptoSnapshotResp, IndexRowState,
    SparkPointDto, INVALID_ARGUMENT, MAX_CRYPTO_SPARK_POINTS, UNIVERSE_CRYP_DEFAULT, UPSTREAM,
};
use sentinel_providers::stream::perps::rest::{BinanceRest, HlAssetCtx, HyperliquidRest, Kline};
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

/// Quote cadence (premium index, Hyperliquid contexts).
const QUOTE_EVERY: SignedDuration = SignedDuration::from_secs(15);
/// Open-interest cadence (Binance).
const OI_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// 15-minute bar cadence.
const INTRADAY_EVERY: SignedDuration = SignedDuration::from_secs(5 * 60);
/// Daily bar cadence (also on a new UTC day).
const DAILY_EVERY: SignedDuration = SignedDuration::from_hours(6);
/// Funding-interval cadence.
const FUNDING_INFO_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// How long a cold request waits for the first quotes.
const COLD_WAIT: Duration = Duration::from_secs(6);
/// 15-minute bars of five UTC days.
const INTRADAY_BARS: u32 = 480;
/// Daily bars (covers 1 January of the previous year's end plus slack).
const DAILY_BARS: u32 = 400;
/// Default Binance funding interval.
const DEFAULT_FUNDING_SECS: u32 = 8 * 3_600;
/// Hyperliquid funds hourly.
const HL_FUNDING_HOURS: f64 = 1.0;

/// Where a row's values come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Venue {
    /// Binance USD-M spot index of a pair (coins).
    BinanceIndex,
    /// Binance USD-M perpetual.
    BinancePerp,
    /// Hyperliquid perpetual.
    Hyperliquid,
}

/// One row of the curated `CRYP.DEFAULT` universe (mirrors `data/universes/cryp.ts`).
#[derive(Debug, Clone, Copy)]
pub struct CryptoSpec {
    /// Instrument key (`spot:BTC`, `binance:BTCUSDT`, `hyperliquid:BTC`).
    pub id: &'static str,
    /// Coin or perpetual.
    pub kind: CryptoRowKind,
    /// Source.
    pub venue: Venue,
    /// Venue symbol (Binance pair / symbol, Hyperliquid coin).
    pub symbol: &'static str,
}

const fn coin(id: &'static str, symbol: &'static str) -> CryptoSpec {
    CryptoSpec {
        id,
        kind: CryptoRowKind::Coin,
        venue: Venue::BinanceIndex,
        symbol,
    }
}

const fn perp(id: &'static str, venue: Venue, symbol: &'static str) -> CryptoSpec {
    CryptoSpec {
        id,
        kind: CryptoRowKind::Perp,
        venue,
        symbol,
    }
}

/// The `CRYP.DEFAULT` universe: 15 coins (the first ten are the "Sentinel Crypto 10"),
/// then six perpetuals.
pub const CRYP_DEFAULT: [CryptoSpec; 21] = [
    coin("spot:BTC", "BTCUSDT"),
    coin("spot:ETH", "ETHUSDT"),
    coin("spot:XRP", "XRPUSDT"),
    coin("spot:BNB", "BNBUSDT"),
    coin("spot:SOL", "SOLUSDT"),
    coin("spot:DOGE", "DOGEUSDT"),
    coin("spot:TRX", "TRXUSDT"),
    coin("spot:ADA", "ADAUSDT"),
    coin("spot:LINK", "LINKUSDT"),
    coin("spot:AVAX", "AVAXUSDT"),
    coin("spot:XLM", "XLMUSDT"),
    coin("spot:BCH", "BCHUSDT"),
    coin("spot:LTC", "LTCUSDT"),
    coin("spot:DOT", "DOTUSDT"),
    coin("spot:ETC", "ETCUSDT"),
    perp("binance:BTCUSDT", Venue::BinancePerp, "BTCUSDT"),
    perp("binance:ETHUSDT", Venue::BinancePerp, "ETHUSDT"),
    perp("binance:SOLUSDT", Venue::BinancePerp, "SOLUSDT"),
    perp("hyperliquid:BTC", Venue::Hyperliquid, "BTC"),
    perp("hyperliquid:ETH", Venue::Hyperliquid, "ETH"),
    perp("hyperliquid:SOL", Venue::Hyperliquid, "SOL"),
];

#[derive(Debug, Clone)]
struct Quote {
    last: f64,
    index: Option<f64>,
    mark: Option<f64>,
    funding_rate: Option<f64>,
    funding_hours: Option<f64>,
    last_at: Option<Timestamp>,
    hl_oi_base: Option<f64>,
    known_at: Timestamp,
}

#[derive(Debug, Clone)]
struct Bars {
    bars: Vec<Kline>,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct RowCache {
    quote: Option<Quote>,
    oi: Option<(f64, Timestamp)>,
    intraday: Option<Bars>,
    daily: Option<Bars>,
    error: Option<&'static str>,
}

#[derive(Debug, Default)]
struct Cache {
    rows: HashMap<&'static str, RowCache>,
    refreshing: bool,
    funding_secs: HashMap<String, u32>,
    next_quote: Option<Timestamp>,
    next_oi: Option<Timestamp>,
    next_intraday: Option<Timestamp>,
    next_daily: Option<Timestamp>,
    daily_utc_date: Option<Date>,
    next_funding_info: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Due {
    quote: bool,
    oi: bool,
    intraday: bool,
    daily: bool,
    funding_info: bool,
}

impl Due {
    const fn any(self) -> bool {
        self.quote || self.oi || self.intraday || self.daily || self.funding_info
    }
}

/// The `market.crypto_snapshot` service.
pub struct CryptoService {
    clock: Arc<dyn HostClock>,
    binance: Option<BinanceRest>,
    hyperliquid: Option<HyperliquidRest>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for CryptoService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CryptoService")
            .field("binance", &self.binance.is_some())
            .field("hyperliquid", &self.hyperliquid.is_some())
            .finish_non_exhaustive()
    }
}

fn ms(at: Timestamp) -> i64 {
    at.as_millisecond()
}

fn from_ms(value: i64) -> Option<Timestamp> {
    Timestamp::from_millisecond(value).ok()
}

fn utc_date(at: Timestamp) -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(at).date()
}

/// The newest `MAX_CRYPTO_SPARK_POINTS` bars as closes, oldest first.
fn tail_points<'a>(bars: impl Iterator<Item = &'a Kline>) -> Vec<SparkPointDto> {
    let mut out: Vec<SparkPointDto> = bars
        .map(|k| SparkPointDto {
            at: k.open_ms.div_euclid(1_000),
            close: k.close,
        })
        .collect();
    let extra = out.len().saturating_sub(MAX_CRYPTO_SPARK_POINTS);
    out.drain(..extra);
    out
}

fn utc_midnight(date: Date) -> Option<Timestamp> {
    jiff::tz::TimeZone::UTC
        .to_ambiguous_timestamp(date.to_datetime(jiff::civil::Time::midnight()))
        .compatible()
        .ok()
}

impl CryptoService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        binance: Option<BinanceRest>,
        hyperliquid: Option<HyperliquidRest>,
    ) -> Self {
        Self {
            clock,
            binance,
            hyperliquid,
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

    /// Answers `market.crypto_snapshot`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn snapshot(
        self: &Arc<Self>,
        req: CryptoSnapshotReq,
    ) -> Result<CryptoSnapshotResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported universe or bad as_of"))?;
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
        let now = self.clock.now();
        let cache = self.lock();
        let rows = CRYP_DEFAULT
            .iter()
            .map(|spec| self.row(spec, cache.rows.get(spec.id), as_of, now))
            .collect();
        Ok(CryptoSnapshotResp {
            universe: UNIVERSE_CRYP_DEFAULT.to_owned(),
            refreshing: cache.refreshing,
            rows,
        })
    }

    fn is_cold(&self) -> bool {
        let cache = self.lock();
        cache.refreshing && !cache.rows.values().any(|r| r.quote.is_some())
    }

    fn maybe_refresh(self: &Arc<Self>) -> bool {
        let now = self.clock.now();
        let due = {
            let mut cache = self.lock();
            if cache.refreshing {
                return false;
            }
            let at = |next: Option<Timestamp>| next.is_none_or(|n| now >= n);
            let due = Due {
                quote: at(cache.next_quote),
                oi: self.binance.is_some() && at(cache.next_oi),
                intraday: at(cache.next_intraday),
                daily: at(cache.next_daily) || cache.daily_utc_date != Some(utc_date(now)),
                funding_info: self.binance.is_some() && at(cache.next_funding_info),
            };
            if !due.any() || (self.binance.is_none() && self.hyperliquid.is_none()) {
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

    async fn refresh(&self, due: Due) {
        if due.funding_info {
            self.refresh_funding_info().await;
        }
        if due.quote {
            self.refresh_quotes().await;
            self.bump();
        }
        if due.oi {
            self.refresh_open_interest().await;
        }
        if due.intraday {
            self.refresh_bars(false).await;
            self.bump();
        }
        if due.daily {
            self.refresh_bars(true).await;
            self.bump();
        }
    }

    async fn refresh_funding_info(&self) {
        let Some(binance) = &self.binance else { return };
        let result = binance.funding_intervals().await;
        let now = self.clock.now();
        let mut cache = self.lock();
        cache.next_funding_info = Some(now + FUNDING_INFO_EVERY);
        match result {
            Ok(map) => cache.funding_secs = map,
            Err(e) => {
                tracing::warn!(code = provider_error_code(&e), "cryp: fundingInfo failed");
            }
        }
    }

    async fn refresh_quotes(&self) {
        let binance = match &self.binance {
            Some(b) => Some(b.premium_index().await),
            None => None,
        };
        let hyperliquid = match &self.hyperliquid {
            Some(h) => Some(h.meta_and_asset_ctxs().await),
            None => None,
        };
        let now = self.clock.now();
        let mut cache = self.lock();
        cache.next_quote = Some(now + QUOTE_EVERY);
        let funding_secs = cache.funding_secs.clone();
        match binance {
            Some(Ok(rows)) => {
                let by: HashMap<&str, _> = rows.iter().map(|r| (r.symbol.as_str(), r)).collect();
                for spec in CRYP_DEFAULT
                    .iter()
                    .filter(|s| s.venue != Venue::Hyperliquid)
                {
                    let row = cache.rows.entry(spec.id).or_default();
                    let Some(p) = by.get(spec.symbol) else {
                        row.error = Some(UPSTREAM);
                        continue;
                    };
                    let hours = f64::from(
                        funding_secs
                            .get(spec.symbol)
                            .copied()
                            .unwrap_or(DEFAULT_FUNDING_SECS),
                    ) / 3_600.0;
                    let is_coin = spec.venue == Venue::BinanceIndex;
                    row.quote = Some(Quote {
                        last: if is_coin { p.index } else { p.mark },
                        index: Some(p.index),
                        mark: (!is_coin).then_some(p.mark),
                        funding_rate: if is_coin { None } else { p.funding_rate },
                        funding_hours: (!is_coin).then_some(hours),
                        last_at: from_ms(p.time_ms),
                        hl_oi_base: None,
                        known_at: now,
                    });
                    row.error = None;
                }
            }
            Some(Err(e)) => {
                let code = provider_error_code(&e);
                tracing::warn!(code, "cryp: binance premiumIndex failed");
                for spec in CRYP_DEFAULT
                    .iter()
                    .filter(|s| s.venue != Venue::Hyperliquid)
                {
                    cache.rows.entry(spec.id).or_default().error = Some(code);
                }
            }
            None => {}
        }
        match hyperliquid {
            Some(Ok(ctxs)) => {
                let by: HashMap<&str, &HlAssetCtx> =
                    ctxs.iter().map(|c| (c.coin.as_str(), c)).collect();
                for spec in CRYP_DEFAULT
                    .iter()
                    .filter(|s| s.venue == Venue::Hyperliquid)
                {
                    let row = cache.rows.entry(spec.id).or_default();
                    let Some(c) = by.get(spec.symbol) else {
                        row.error = Some(UPSTREAM);
                        continue;
                    };
                    row.quote = Some(Quote {
                        last: c.mark,
                        index: c.oracle,
                        mark: Some(c.mark),
                        funding_rate: c.funding,
                        funding_hours: Some(HL_FUNDING_HOURS),
                        last_at: None,
                        hl_oi_base: c.open_interest,
                        known_at: now,
                    });
                    row.error = None;
                }
            }
            Some(Err(e)) => {
                let code = provider_error_code(&e);
                tracing::warn!(code, "cryp: hyperliquid contexts failed");
                for spec in CRYP_DEFAULT
                    .iter()
                    .filter(|s| s.venue == Venue::Hyperliquid)
                {
                    cache.rows.entry(spec.id).or_default().error = Some(code);
                }
            }
            None => {}
        }
    }

    async fn refresh_open_interest(&self) {
        let Some(binance) = &self.binance else { return };
        let mut failures = 0usize;
        for spec in CRYP_DEFAULT
            .iter()
            .filter(|s| s.venue == Venue::BinancePerp)
        {
            let result = binance.open_interest(spec.symbol).await;
            let now = self.clock.now();
            match result {
                Ok(oi) => {
                    self.lock().rows.entry(spec.id).or_default().oi = Some((oi.base, now));
                }
                Err(_) => failures += 1,
            }
        }
        if failures > 0 {
            tracing::warn!(failures, "cryp: binance open interest failed");
        }
        self.lock().next_oi = Some(self.clock.now() + OI_EVERY);
    }

    /// 15-minute bars (`daily = false`) or daily bars (`daily = true`) of every row.
    async fn refresh_bars(&self, daily: bool) {
        let now = self.clock.now();
        let mut failures = 0usize;
        for spec in &CRYP_DEFAULT {
            let result = match (spec.venue, &self.binance, &self.hyperliquid) {
                (Venue::BinanceIndex, Some(b), _) => {
                    let (interval, limit) = if daily {
                        ("1d", DAILY_BARS)
                    } else {
                        ("15m", INTRADAY_BARS)
                    };
                    Some(b.index_klines(spec.symbol, interval, limit).await)
                }
                (Venue::BinancePerp, Some(b), _) => {
                    let (interval, limit) = if daily {
                        ("1d", DAILY_BARS)
                    } else {
                        ("15m", INTRADAY_BARS)
                    };
                    Some(b.mark_klines(spec.symbol, interval, limit).await)
                }
                (Venue::Hyperliquid, _, Some(h)) => {
                    let (interval, span) = if daily {
                        ("1d", SignedDuration::from_hours(24 * i64::from(DAILY_BARS)))
                    } else {
                        (
                            "15m",
                            SignedDuration::from_mins(15 * i64::from(INTRADAY_BARS)),
                        )
                    };
                    Some(
                        h.candles(spec.symbol, interval, ms(now - span), ms(now))
                            .await,
                    )
                }
                _ => None,
            };
            let Some(result) = result else { continue };
            let captured = self.clock.now();
            let mut cache = self.lock();
            let row = cache.rows.entry(spec.id).or_default();
            match result {
                Ok(bars) => {
                    let bars = Some(Bars {
                        bars,
                        known_at: captured,
                    });
                    if daily {
                        row.daily = bars;
                    } else {
                        row.intraday = bars;
                    }
                }
                Err(_) => failures += 1,
            }
        }
        if failures > 0 {
            tracing::warn!(failures, daily, "cryp: venue bars failed");
        }
        let now = self.clock.now();
        let mut cache = self.lock();
        if daily {
            cache.next_daily = Some(now + DAILY_EVERY);
            cache.daily_utc_date = Some(utc_date(now));
        } else {
            cache.next_intraday = Some(now + INTRADAY_EVERY);
        }
    }

    fn row(
        &self,
        spec: &CryptoSpec,
        cache: Option<&RowCache>,
        as_of: Timestamp,
        now: Timestamp,
    ) -> CryptoRowDto {
        let empty = RowCache::default();
        let cache = cache.unwrap_or(&empty);
        let enabled = match spec.venue {
            Venue::BinanceIndex | Venue::BinancePerp => self.binance.is_some(),
            Venue::Hyperliquid => self.hyperliquid.is_some(),
        };
        let mut dto = blank(spec);
        if !enabled {
            dto.reason = Some(sentinel_core::shp1::NO_SOURCE.to_owned());
            return dto;
        }
        let quote = cache.quote.as_ref().filter(|q| q.known_at <= as_of);
        let Some(q) = quote else {
            dto.state = if cache.quote.is_some() {
                dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
                IndexRowState::Unavailable
            } else if let Some(code) = cache.error {
                dto.reason = Some(code.to_owned());
                IndexRowState::Unavailable
            } else {
                IndexRowState::Pending
            };
            return dto;
        };
        dto.state = IndexRowState::Live;
        dto.last = Some(q.last);
        dto.last_at = q.last_at.map(rfc3339);
        dto.index_price = q.index;
        dto.mark_price = q.mark;
        dto.known_at = Some(rfc3339(q.known_at));
        if let (Some(rate), Some(hours)) = (q.funding_rate, q.funding_hours) {
            if hours > 0.0 {
                dto.funding_rate = Some(rate);
                dto.funding_interval_hours = Some(hours);
                dto.funding_8h = Some(rate * 8.0 / hours);
                dto.funding_apr = Some(rate * 24.0 * 365.0 / hours);
            }
        }
        let oi_base = match spec.venue {
            Venue::Hyperliquid => q.hl_oi_base,
            Venue::BinancePerp => cache.oi.filter(|(_, at)| *at <= as_of).map(|(v, _)| v),
            Venue::BinanceIndex => None,
        };
        if let Some(base) = oi_base {
            dto.open_interest_base = Some(base);
            dto.open_interest_usd = q.mark.map(|m| base * m);
        }
        // The reference point is the capture time of the quote, never a later "now".
        let ref_at = q.known_at.min(now);
        if let Some(daily) = cache.daily.as_ref().filter(|b| b.known_at <= as_of) {
            let today = utc_date(ref_at);
            if let Some(midnight) = utc_midnight(today) {
                let today_ms = ms(midnight);
                let yesterday_ms = today_ms - 86_400_000;
                dto.open_utc = daily
                    .bars
                    .iter()
                    .find(|k| k.open_ms == today_ms)
                    .map(|k| k.open);
                dto.prev_close = daily
                    .bars
                    .iter()
                    .find(|k| k.open_ms == yesterday_ms)
                    .map(|k| k.close);
                // Closed UTC days only (the forming day is never a daily close).
                dto.daily = tail_points(daily.bars.iter().filter(|k| k.open_ms < today_ms));
            }
        }
        if let Some(intra) = cache.intraday.as_ref().filter(|b| b.known_at <= as_of) {
            let ref_ms = ms(ref_at);
            let day_ago = ref_ms - 86_400_000;
            let last_day: Vec<&Kline> = intra
                .bars
                .iter()
                .filter(|k| k.open_ms >= day_ago && k.open_ms <= ref_ms)
                .collect();
            dto.hi_24h = last_day.iter().map(|k| k.high).reduce(f64::max);
            dto.lo_24h = last_day.iter().map(|k| k.low).reduce(f64::min);
            dto.close_24h_ago = intra
                .bars
                .iter()
                .rev()
                .find(|k| k.close_ms <= day_ago)
                .map(|k| k.close);
            let first_day = utc_date(ref_at)
                .checked_sub(4.days())
                .ok()
                .and_then(utc_midnight)
                .map_or(i64::MIN, ms);
            dto.spark = tail_points(
                intra
                    .bars
                    .iter()
                    .filter(|k| k.open_ms >= first_day && k.open_ms <= ref_ms),
            );
        }
        dto
    }
}

fn blank(spec: &CryptoSpec) -> CryptoRowDto {
    CryptoRowDto {
        instrument: spec.id.to_owned(),
        kind: spec.kind,
        state: IndexRowState::Unavailable,
        reason: None,
        last: None,
        last_at: None,
        index_price: None,
        mark_price: None,
        funding_rate: None,
        funding_interval_hours: None,
        funding_8h: None,
        funding_apr: None,
        open_interest_base: None,
        open_interest_usd: None,
        open_utc: None,
        prev_close: None,
        hi_24h: None,
        lo_24h: None,
        close_24h_ago: None,
        known_at: None,
        spark: Vec::new(),
        daily: Vec::new(),
    }
}
