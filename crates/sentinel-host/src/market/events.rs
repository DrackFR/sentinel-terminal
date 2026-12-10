//! The `IPO`, `HALT` and `TREND` monitors behind the Desktop-only `market.events` op
//! (SPEC-0021 Amendment A7). In memory only (display references, never persisted):
//!
//! * `ipo`: the Nasdaq.com IPO calendar of this month and the next (**personal use**,
//!   only while `personal_use_sources_enabled` is on), every 30 min;
//! * `halts`: the official, public, keyless Nasdaq Trader trade halts RSS, every 60 s
//!   (a halt is never shown before its halt instant, Rule D3);
//! * `trending`: Yahoo's trending US tickers with their quotes (**personal use**), every
//!   5 min.
//!
//! Rule D3: every answer carries its capture time; one captured after `as_of` is
//! withheld (`NOT_KNOWN_AS_OF`).

use std::sync::Arc;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, ToSpan};
use sentinel_core::shp1::{
    EventsReq, EventsResp, HaltDto, IpoDto, TrendDto, INVALID_ARGUMENT, MAX_EVENT_ROWS, UPSTREAM,
};
use sentinel_providers::official::nasdaq_halts::{NasdaqHalts, TradeHalt, NASDAQ_TRADER};
use sentinel_providers::personal::nasdaq::{IpoDeal, NasdaqIpo, NASDAQ};
use sentinel_providers::personal::yahoo::{Yahoo, YahooBatchQuote};

use super::keyed::{no_source, Keyed};
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const IPO_EVERY: SignedDuration = SignedDuration::from_mins(30);
const HALTS_EVERY: SignedDuration = SignedDuration::from_secs(60);
const TREND_EVERY: SignedDuration = SignedDuration::from_mins(5);
const RETRY: SignedDuration = SignedDuration::from_secs(60);
/// Trending tickers asked for.
const TREND_COUNT: u32 = 25;
const YAHOO: &str = "yahoo";

/// The trending tickers and their quotes.
struct Trending {
    symbols: Vec<String>,
    quotes: Vec<YahooBatchQuote>,
}

/// The `market.events` service.
pub struct EventsService {
    clock: Arc<dyn HostClock>,
    ipo: Option<NasdaqIpo>,
    halts: Option<NasdaqHalts>,
    yahoo: Option<Arc<Yahoo>>,
    ipo_cache: Arc<Keyed<Vec<IpoDeal>>>,
    halts_cache: Arc<Keyed<Vec<TradeHalt>>>,
    trend_cache: Arc<Keyed<Trending>>,
}

impl std::fmt::Debug for EventsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventsService")
            .field("ipo", &self.ipo.is_some())
            .field("halts", &self.halts.is_some())
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

impl EventsService {
    /// `ipo` and `yahoo` are `Some` only while personal-use sources are on.
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        ipo: Option<NasdaqIpo>,
        halts: Option<NasdaqHalts>,
        yahoo: Option<Arc<Yahoo>>,
    ) -> Self {
        Self {
            ipo_cache: Keyed::new(Arc::clone(&clock), IPO_EVERY, RETRY, 1),
            halts_cache: Keyed::new(Arc::clone(&clock), HALTS_EVERY, RETRY, 1),
            trend_cache: Keyed::new(Arc::clone(&clock), TREND_EVERY, RETRY, 1),
            clock,
            ipo,
            halts,
            yahoo,
        }
    }

    /// Answers `market.events`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn events(
        self: &Arc<Self>,
        req: EventsReq,
    ) -> Result<EventsResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported kind or bad as_of"))?;
        let mut resp = EventsResp {
            kind: req.kind.clone(),
            refreshing: false,
            source: no_source(NASDAQ, true),
            ipos: Vec::new(),
            halts: Vec::new(),
            trending: Vec::new(),
        };
        match req.kind.as_str() {
            "ipo" => {
                let Some(client) = self.ipo.clone() else {
                    return Ok(resp);
                };
                let today = TimeZone::get("America/New_York")
                    .map(|tz| tz.to_datetime(self.clock.now()).date())
                    .map_err(|_| (INVALID_ARGUMENT, "time zone"))?;
                let next = today.first_of_month().saturating_add(1.month());
                let snap = self
                    .ipo_cache
                    .get("ipo", move || async move {
                        let mut deals = Vec::new();
                        for d in [today, next] {
                            let month = client
                                .month(d.year(), d.month())
                                .await
                                .map_err(|e| provider_error_code(&e))?;
                            deals.extend(month);
                        }
                        // A deal listed in both months appears once.
                        let mut seen = std::collections::HashSet::new();
                        deals.retain(|d| {
                            d.deal_id
                                .as_ref()
                                .is_none_or(|id| seen.insert((id.clone(), d.status)))
                        });
                        Ok(deals)
                    })
                    .await;
                resp.refreshing = snap.refreshing;
                resp.source = snap.source(as_of, NASDAQ, true);
                if let Some((deals, _)) = snap.visible(as_of) {
                    resp.ipos = deals.iter().take(MAX_EVENT_ROWS).map(ipo_dto).collect();
                }
            }
            "halts" => {
                resp.source = no_source(NASDAQ_TRADER, false);
                let Some(client) = self.halts.clone() else {
                    return Ok(resp);
                };
                let snap = self
                    .halts_cache
                    .get("halts", move || async move {
                        client.fetch().await.map_err(|e| provider_error_code(&e))
                    })
                    .await;
                resp.refreshing = snap.refreshing;
                resp.source = snap.source(as_of, NASDAQ_TRADER, false);
                if let Some((halts, _)) = snap.visible(as_of) {
                    resp.halts = halts
                        .iter()
                        // A halt is not known before it happened.
                        .filter(|h| h.halted_at.is_none_or(|at| at <= as_of))
                        .take(MAX_EVENT_ROWS)
                        .map(halt_dto)
                        .collect();
                }
            }
            _ => {
                resp.source = no_source(YAHOO, true);
                let Some(yahoo) = self.yahoo.clone() else {
                    return Ok(resp);
                };
                let snap = self
                    .trend_cache
                    .get("trending", move || async move {
                        let symbols = yahoo
                            .fetch_trending("US", TREND_COUNT)
                            .await
                            .map_err(|e| provider_error_code(&e))?;
                        if symbols.is_empty() {
                            return Err(UPSTREAM);
                        }
                        let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
                        // Quotes are best effort: the list stands without them.
                        let quotes = yahoo.fetch_quote_batch(&refs).await.unwrap_or_default();
                        Ok(Trending { symbols, quotes })
                    })
                    .await;
                resp.refreshing = snap.refreshing;
                resp.source = snap.source(as_of, YAHOO, true);
                if let Some((t, _)) = snap.visible(as_of) {
                    resp.trending = trend_rows(t);
                }
            }
        }
        Ok(resp)
    }
}

fn ipo_dto(d: &IpoDeal) -> IpoDto {
    IpoDto {
        status: d.status.to_owned(),
        symbol: d.symbol.clone(),
        company: d.company.clone(),
        exchange: d.exchange.clone(),
        price: d.price,
        price_range: d.price_range.clone(),
        shares: d.shares,
        amount: d.amount,
        date: d.date.map(|x| x.to_string()),
    }
}

fn halt_dto(h: &TradeHalt) -> HaltDto {
    HaltDto {
        symbol: h.symbol.clone(),
        name: h.name.clone(),
        market: h.market.clone(),
        reason: h.reason.clone(),
        halted_at: h.halted_at.map(rfc3339),
        resumed_at: h.resume_trade_at.map(rfc3339),
        resume_quote_at: h.resume_quote_at.map(rfc3339),
    }
}

fn trend_rows(t: &Trending) -> Vec<TrendDto> {
    t.symbols
        .iter()
        .enumerate()
        .take(MAX_EVENT_ROWS)
        .map(|(i, s)| {
            let q = t.quotes.iter().find(|q| &q.symbol == s);
            TrendDto {
                rank: u32::try_from(i + 1).unwrap_or(u32::MAX),
                symbol: s.clone(),
                name: q.and_then(|q| q.name.clone()),
                price: q.map(|q| q.price),
                change_pct: q.and_then(|q| {
                    q.prev_close
                        .filter(|p| *p > 0.0)
                        .map(|p| q.price / p - 1.0)
                        .filter(|c| c.is_finite())
                }),
                volume: q.and_then(|q| q.volume),
                market_cap: q.and_then(|q| q.market_cap),
                currency: q.and_then(|q| q.currency.clone()),
            }
        })
        .collect()
}
