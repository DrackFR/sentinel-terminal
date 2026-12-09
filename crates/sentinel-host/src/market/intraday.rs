//! `GIP` intraday bars behind the Desktop-only `market.intraday` op (SPEC-0011 C2,
//! SPEC-0021 Amendment A5).
//!
//! The widget names the listing it shows (`ticker`, `exchange`) and its FIGI; the host
//! verifies that the listing resolves to that FIGI (Rule D1) before any request, maps it
//! to the vendor symbol itself and fetches personal-use Yahoo bars (`1m` over 5 days,
//! `5m`/`15m` over a month, regular session only). Personal-use sources **off**: no
//! request, `unavailable` with `NO_SOURCE`.
//!
//! Bars are display references kept in memory, **never persisted** (stored history keeps
//! daily bars only). The bar whose interval had not ended at capture is flagged `forming`
//! and is never treated as final. Rule D3: a capture after `as_of` is withheld and bars
//! opening after `as_of` are cut.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    IndexRowState, IntradayBarDto, IntradayReq, IntradayResp, MonitorSourceDto,
    IDENTITY_UNAVAILABLE, IDENTITY_UNVERIFIED, INVALID_ARGUMENT, MAX_INTRADAY_BARS, NO_ROUTE,
    NO_SOURCE,
};
use sentinel_providers::personal::yahoo::{
    to_yahoo_symbol, Yahoo, YahooIntradayInterval, YahooIntradayOutput, YahooIntradayRange,
};

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::identity::{check_listing, HostIdentity, ListingCheck};
use crate::ingest::route::Route;
use crate::ingest::source::provider_error_code;

/// `(vendor interval, range, bar seconds, refresh cadence)` of an interval.
fn spec_of(
    interval: &str,
) -> (
    YahooIntradayInterval,
    YahooIntradayRange,
    i64,
    SignedDuration,
) {
    match interval {
        "5m" => (
            YahooIntradayInterval::Min5,
            YahooIntradayRange::Month1,
            300,
            SignedDuration::from_secs(120),
        ),
        "15m" => (
            YahooIntradayInterval::Min15,
            YahooIntradayRange::Month1,
            900,
            SignedDuration::from_secs(300),
        ),
        _ => (
            YahooIntradayInterval::Min1,
            YahooIntradayRange::Day5,
            60,
            SignedDuration::from_secs(60),
        ),
    }
}

#[derive(Debug)]
struct Series {
    bars: Vec<IntradayBarDto>,
    tz: Option<String>,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct Entry {
    data: Option<Arc<Series>>,
    error: Option<&'static str>,
    next: Option<Timestamp>,
}

/// `(figi, ticker, exchange, interval)`.
type Key = (String, String, String, String);

/// The `market.intraday` service.
pub struct IntradayService {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    identity: Arc<dyn HostIdentity>,
    entries: Mutex<HashMap<Key, Entry>>,
    /// One vendor fetch at a time (the provider limiter paces them further).
    fetching: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for IntradayService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntradayService")
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

fn source(state: IndexRowState, reason: Option<&str>) -> MonitorSourceDto {
    MonitorSourceDto {
        state,
        reason: reason.map(str::to_owned),
        source: None,
        personal_use: false,
        known_at: None,
        delay_minutes: None,
    }
}

impl IntradayService {
    /// `yahoo` is `Some` only when personal-use sources are on.
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        yahoo: Option<Arc<Yahoo>>,
        identity: Arc<dyn HostIdentity>,
    ) -> Self {
        Self {
            clock,
            yahoo,
            identity,
            entries: Mutex::new(HashMap::new()),
            fetching: tokio::sync::Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `market.intraday`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn intraday(
        &self,
        req: IntradayReq,
    ) -> Result<IntradayResp, (&'static str, &'static str)> {
        let (figi, as_of) = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad figi, listing, interval or as_of"))?;
        let mut resp = IntradayResp {
            figi: figi.as_str().to_owned(),
            interval: req.interval.clone(),
            source: source(IndexRowState::Unavailable, Some(NO_SOURCE)),
            bars: Vec::new(),
            forming: false,
            exchange_tz: None,
        };
        let Some(yahoo) = self.yahoo.clone() else {
            return Ok(resp);
        };
        let Some(route) = Route::for_token(&req.exchange) else {
            resp.source.reason = Some(NO_ROUTE.to_owned());
            return Ok(resp);
        };
        let key: Key = (
            figi.as_str().to_owned(),
            req.ticker.clone(),
            req.exchange.clone(),
            req.interval.clone(),
        );
        let now = self.clock.now();
        let due = self
            .lock()
            .get(&key)
            .is_none_or(|e| e.next.is_none_or(|n| n <= now));
        if due {
            let _gate = self.fetching.lock().await;
            // Another request may have refreshed the entry while this one waited.
            let still_due = self
                .lock()
                .get(&key)
                .is_none_or(|e| e.next.is_none_or(|n| n <= self.clock.now()));
            if still_due {
                let result = self.fetch(&yahoo, &route, &req, &figi).await;
                let (.., cadence) = spec_of(&req.interval);
                let at = self.clock.now();
                let mut entries = self.lock();
                let entry = entries.entry(key.clone()).or_default();
                entry.next = Some(at + cadence);
                match result {
                    Ok(series) => {
                        entry.data = Some(Arc::new(series));
                        entry.error = None;
                    }
                    Err(code) => {
                        tracing::warn!(code, interval = %req.interval, "gip: intraday fetch failed");
                        entry.error = Some(code);
                    }
                }
            }
        }
        let entries = self.lock();
        let entry = entries.get(&key);
        match entry.map(|e| (&e.data, e.error)) {
            Some((_, Some(code))) if matches!(code, IDENTITY_UNVERIFIED | IDENTITY_UNAVAILABLE) => {
                resp.source.reason = Some(code.to_owned());
            }
            Some((Some(s), _)) if s.known_at <= as_of => {
                let cut = as_of.as_second();
                resp.bars = s.bars.iter().filter(|b| b.at <= cut).copied().collect();
                let (.., step, _) = spec_of(&req.interval);
                let horizon = s.known_at.as_second().min(cut);
                resp.forming = resp.bars.last().is_some_and(|b| b.at + step > horizon);
                resp.exchange_tz.clone_from(&s.tz);
                resp.source = MonitorSourceDto {
                    state: IndexRowState::Live,
                    reason: None,
                    source: Some("yahoo".to_owned()),
                    personal_use: true,
                    known_at: Some(rfc3339(s.known_at)),
                    delay_minutes: None,
                };
            }
            Some((Some(_), _)) => resp.source.reason = Some(NOT_KNOWN_AS_OF.to_owned()),
            Some((None, Some(code))) => resp.source.reason = Some(code.to_owned()),
            _ => {
                resp.source.state = IndexRowState::Pending;
                resp.source.reason = None;
            }
        }
        Ok(resp)
    }

    async fn fetch(
        &self,
        yahoo: &Yahoo,
        route: &Route,
        req: &IntradayReq,
        figi: &sentinel_core::Figi,
    ) -> Result<Series, &'static str> {
        // Rule D1: the listing must resolve to the requested FIGI before any vendor call.
        match check_listing(
            self.identity.as_ref(),
            &req.ticker,
            &req.exchange,
            figi,
            &rfc3339(self.clock.now()),
        )
        .await
        {
            ListingCheck::Verified => {}
            ListingCheck::Unverified => return Err(IDENTITY_UNVERIFIED),
            ListingCheck::Unavailable => return Err(IDENTITY_UNAVAILABLE),
        }
        let symbol = to_yahoo_symbol(&req.ticker, Some(route.exchange_token()))
            .map_err(|e| provider_error_code(&e))?;
        let (interval, range, ..) = spec_of(&req.interval);
        let out = yahoo
            .fetch_intraday(&symbol, interval, range)
            .await
            .map_err(|e| provider_error_code(&e))?;
        Ok(series_of(&out))
    }
}

/// The finite bars of an answer, oldest first, at most [`MAX_INTRADAY_BARS`] (the most
/// recent).
fn series_of(out: &YahooIntradayOutput) -> Series {
    let mut bars: Vec<IntradayBarDto> = out
        .bars
        .iter()
        .filter(|b| {
            b.open.is_finite() && b.high.is_finite() && b.low.is_finite() && b.close.is_finite()
        })
        .map(|b| IntradayBarDto {
            at: b.timestamp_ns.div_euclid(1_000_000_000),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: Some(b.volume).filter(|v| v.is_finite() && *v >= 0.0),
        })
        .collect();
    bars.sort_by_key(|b| b.at);
    bars.dedup_by_key(|b| b.at);
    let cut = bars.len().saturating_sub(MAX_INTRADAY_BARS);
    bars.drain(..cut);
    Series {
        bars,
        tz: out.meta.timezone.clone(),
        known_at: out.captured_at,
    }
}
