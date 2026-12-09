//! `GRID` mini-chart bars served by the host (SPEC-0021 Amendment A3): the Desktop-only
//! `market.bars` op.
//!
//! Instruments are host-owned ids (`idx:SPX`, `cmd:CL`, `us:AAPL`, `br:PETR4`; the host
//! maps them to vendor symbols, [`super::catalog::grid_symbol`]); an unknown id is never
//! fetched. Source: personal-use Yahoo charts (`1D`→5m, `5D`→15m, `1M`→60m,
//! `3M`/`6M`/`YTD`/`1Y`→1d, `5Y`→1wk). Personal-use sources **off**: no request, every
//! series `unavailable` with `NO_SOURCE`.
//!
//! Bars are display references kept in memory (never persisted). A request is answered
//! from the cache; due series are queued (the requested page first) and fetched one at
//! a time by a single background worker under the provider's limiter. Rule D3: a series
//! captured after `as_of` is withheld and bars after `as_of` are cut.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    BarDto, BarSeriesDto, BarsReq, BarsResp, IndexRowState, MonitorSourceDto, INVALID_ARGUMENT,
    MAX_BARS_PER_SERIES, NO_SOURCE,
};
use sentinel_providers::personal::yahoo::{Yahoo, YahooChartSpan, YahooIntradayOutput};
use tokio::sync::watch;

use super::catalog::grid_symbol;
use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

/// Reason of an instrument id outside the host catalogs.
pub const UNKNOWN_INSTRUMENT: &str = "UNKNOWN_INSTRUMENT";
/// How long a cold request waits for the first series.
const COLD_WAIT: Duration = Duration::from_secs(6);

/// `(span, interval label, refresh cadence)` of a range.
fn span_of(range: &str) -> (YahooChartSpan, &'static str, SignedDuration) {
    match range {
        "1D" => (YahooChartSpan::Day1, "5m", SignedDuration::from_secs(60)),
        "5D" => (YahooChartSpan::Day5, "15m", SignedDuration::from_secs(180)),
        "1M" => (
            YahooChartSpan::Month1,
            "60m",
            SignedDuration::from_secs(600),
        ),
        "3M" => (YahooChartSpan::Month3, "1d", SignedDuration::from_hours(1)),
        "6M" => (YahooChartSpan::Month6, "1d", SignedDuration::from_hours(1)),
        "YTD" => (YahooChartSpan::Ytd, "1d", SignedDuration::from_hours(1)),
        "5Y" => (YahooChartSpan::Year5, "1wk", SignedDuration::from_hours(6)),
        _ => (YahooChartSpan::Year1, "1d", SignedDuration::from_hours(1)),
    }
}

#[derive(Debug)]
struct Series {
    bars: Vec<BarDto>,
    last: Option<f64>,
    base_close: Option<f64>,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct Entry {
    data: Option<Arc<Series>>,
    error: Option<&'static str>,
    next: Option<Timestamp>,
    queued: bool,
}

type Key = (String, &'static str);

#[derive(Debug, Default)]
struct State {
    entries: HashMap<Key, Entry>,
    queue: VecDeque<Key>,
    worker: bool,
}

/// The `market.bars` service.
pub struct BarsService {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    state: Mutex<State>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for BarsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BarsService")
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

impl BarsService {
    /// `yahoo` is `Some` only when personal-use sources are on.
    pub(crate) fn new(clock: Arc<dyn HostClock>, yahoo: Option<Arc<Yahoo>>) -> Self {
        Self {
            clock,
            yahoo,
            state: Mutex::new(State::default()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `market.bars`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn bars(
        self: &Arc<Self>,
        req: BarsReq,
    ) -> Result<BarsResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad instruments, range or as_of"))?;
        let range = sentinel_core::shp1::BARS_RANGES
            .iter()
            .copied()
            .find(|r| *r == req.range)
            .ok_or((INVALID_ARGUMENT, "unsupported range"))?;
        let (_, interval, _) = span_of(range);
        let mut progress = self.progress.subscribe();
        let enqueued = self.enqueue(&req.instruments, range);
        if enqueued && self.cold(&req.instruments, range) {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.cold(&req.instruments, range) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let state = self.lock();
        let series = req
            .instruments
            .iter()
            .map(|id| self.series(&state, id, range, interval, as_of))
            .collect();
        Ok(BarsResp {
            range: range.to_owned(),
            refreshing: state.worker,
            series,
        })
    }

    /// `true` while no requested series has a value or an error yet.
    fn cold(&self, ids: &[String], range: &'static str) -> bool {
        let state = self.lock();
        state.worker
            && !ids.iter().any(|id| {
                state
                    .entries
                    .get(&(id.clone(), range))
                    .is_some_and(|e| e.data.is_some() || e.error.is_some())
            })
    }

    /// Queues the due series of the page (in front, page order) and starts the worker.
    /// Returns `true` when anything was queued.
    fn enqueue(self: &Arc<Self>, ids: &[String], range: &'static str) -> bool {
        let Some(yahoo) = self.yahoo.clone() else {
            return false;
        };
        let now = self.clock.now();
        let mut state = self.lock();
        let mut fresh = Vec::new();
        for id in ids {
            if grid_symbol(id).is_none() {
                continue;
            }
            let key = (id.clone(), range);
            let entry = state.entries.entry(key.clone()).or_default();
            if entry.queued || entry.next.is_some_and(|n| now < n) {
                continue;
            }
            entry.queued = true;
            fresh.push(key);
        }
        if fresh.is_empty() {
            return false;
        }
        for key in fresh.into_iter().rev() {
            state.queue.push_front(key);
        }
        if !state.worker {
            state.worker = true;
            let this = Arc::clone(self);
            tokio::spawn(async move { this.work(&yahoo).await });
        }
        true
    }

    async fn work(&self, yahoo: &Yahoo) {
        loop {
            let Some((id, range)) = self.lock().queue.pop_front() else {
                break;
            };
            let result = match grid_symbol(&id) {
                Some(symbol) => yahoo
                    .fetch_chart(symbol, span_of(range).0)
                    .await
                    .map(|out| series_of(&out, range))
                    .map_err(|e| provider_error_code(&e)),
                None => Err(UNKNOWN_INSTRUMENT),
            };
            let now = self.clock.now();
            {
                let mut state = self.lock();
                let entry = state.entries.entry((id, range)).or_default();
                entry.queued = false;
                entry.next = Some(now + span_of(range).2);
                match result {
                    Ok(series) => {
                        entry.data = Some(Arc::new(series));
                        entry.error = None;
                    }
                    Err(code) => {
                        tracing::warn!(code, range, "grid: yahoo chart failed");
                        entry.error = Some(code);
                    }
                }
            }
            self.progress.send_modify(|n| *n = n.wrapping_add(1));
        }
        self.lock().worker = false;
        self.progress.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn series(
        &self,
        state: &State,
        id: &str,
        range: &'static str,
        interval: &'static str,
        as_of: Timestamp,
    ) -> BarSeriesDto {
        let mut source = MonitorSourceDto {
            state: IndexRowState::Unavailable,
            reason: None,
            source: None,
            personal_use: false,
            known_at: None,
            delay_minutes: None,
        };
        let mut out = BarSeriesDto {
            instrument: id.to_owned(),
            source: source.clone(),
            interval: None,
            last: None,
            base_close: None,
            bars: Vec::new(),
        };
        if grid_symbol(id).is_none() {
            source.reason = Some(UNKNOWN_INSTRUMENT.to_owned());
        } else if self.yahoo.is_none() {
            source.reason = Some(NO_SOURCE.to_owned());
        } else {
            let entry = state.entries.get(&(id.to_owned(), range));
            match entry.map(|e| (&e.data, e.error)) {
                Some((Some(s), _)) if s.known_at <= as_of => {
                    let cut = as_of.as_second();
                    out.bars = s.bars.iter().filter(|b| b.at <= cut).copied().collect();
                    out.last = out.bars.last().map(|b| b.close).or(s.last);
                    out.base_close = s.base_close;
                    out.interval = Some(interval.to_owned());
                    source.state = IndexRowState::Live;
                    source.source = Some("yahoo".to_owned());
                    source.personal_use = true;
                    source.known_at = Some(rfc3339(s.known_at));
                }
                Some((Some(_), _)) => source.reason = Some(NOT_KNOWN_AS_OF.to_owned()),
                Some((None, Some(code))) => source.reason = Some(code.to_owned()),
                _ => source.state = IndexRowState::Pending,
            }
        }
        out.source = source;
        out
    }
}

/// Bars of a chart, oldest first, at most [`MAX_BARS_PER_SERIES`] (the most recent).
/// The change base is the previous session's close for `1D`, else the first bar's open.
fn series_of(out: &YahooIntradayOutput, range: &str) -> Series {
    let mut bars: Vec<BarDto> = out
        .bars
        .iter()
        .map(|b| BarDto {
            at: b.timestamp_ns.div_euclid(1_000_000_000),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
        })
        .filter(|b| {
            b.open.is_finite() && b.high.is_finite() && b.low.is_finite() && b.close.is_finite()
        })
        .collect();
    bars.sort_by_key(|b| b.at);
    bars.dedup_by_key(|b| b.at);
    let cut = bars.len().saturating_sub(MAX_BARS_PER_SERIES);
    bars.drain(..cut);
    let base_close = if range == "1D" {
        out.meta.prev_close
    } else {
        bars.first().map(|b| b.open)
    }
    .filter(|v| v.is_finite() && *v > 0.0);
    Series {
        last: out
            .meta
            .regular_market_price
            .filter(|v| v.is_finite())
            .or_else(|| bars.last().map(|b| b.close)),
        bars,
        base_close,
        known_at: out.captured_at,
    }
}
