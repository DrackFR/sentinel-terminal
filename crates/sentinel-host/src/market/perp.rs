//! One perpetual in detail behind the Desktop-only `market.perp_detail` op (SPEC-0021
//! Amendment A5): `HYPE` (context, funding history, book and trades), `DOM` (the
//! aggregated book) and `TAS` (time and sales) of a Hyperliquid perp.
//!
//! Free, public, keyless Hyperliquid info requests through the venue's registry gateway
//! (manifest limiter, breaker, fetch gate), polled only while a panel asks, in memory
//! only (display references, never persisted):
//! * every 3 s: `l2Book` (weight 2);
//! * every 5 s: `recentTrades` (weight 20);
//! * every 15 s: `metaAndAssetCtxs` (mark, oracle, funding, open interest, volume);
//! * every 10 min: `fundingHistory` of the last 7 days.
//!
//! Rule D3: every piece carries its capture time; a piece captured after the request's
//! `as_of` is withheld.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    PerpBookLevelDto, FundingPointDto, IndexRowState, PerpDetailReq, PerpDetailResp, PerpTradeDto,
    INVALID_ARGUMENT, MAX_BOOK_LEVELS, MAX_FUNDING_POINTS, MAX_PERP_TRADES, NO_SOURCE, UPSTREAM,
};
use sentinel_providers::stream::perps::rest::{
    HlAssetCtx, HlBook, HlFunding, HlTrade, HyperliquidRest,
};
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const BOOK_EVERY: SignedDuration = SignedDuration::from_secs(3);
const TRADES_EVERY: SignedDuration = SignedDuration::from_secs(5);
const CTX_EVERY: SignedDuration = SignedDuration::from_secs(15);
const FUNDING_EVERY: SignedDuration = SignedDuration::from_mins(10);
const FUNDING_LOOKBACK: SignedDuration = SignedDuration::from_hours(7 * 24);
const COLD_WAIT: Duration = Duration::from_secs(6);
/// Coins kept in memory at once.
const MAX_COINS: usize = 8;
/// Hyperliquid funds hourly.
const HL_FUNDING_HOURS: f64 = 1.0;

#[derive(Debug, Default)]
struct CoinCache {
    ctx: Option<(HlAssetCtx, Timestamp)>,
    ctx_error: Option<&'static str>,
    book: Option<(HlBook, Timestamp)>,
    trades: Option<(Vec<HlTrade>, Timestamp)>,
    funding: Option<(Vec<HlFunding>, Timestamp)>,
    next_book: Option<Timestamp>,
    next_trades: Option<Timestamp>,
    next_funding: Option<Timestamp>,
    refreshing: bool,
    last_asked: Option<Timestamp>,
}

#[derive(Debug, Default)]
struct Cache {
    coins: HashMap<String, CoinCache>,
    /// Every coin's context (one request serves all).
    next_ctx: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Due {
    ctx: bool,
    book: bool,
    trades: bool,
    funding: bool,
}

/// The `market.perp_detail` service.
pub struct PerpService {
    clock: Arc<dyn HostClock>,
    hyperliquid: Option<HyperliquidRest>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for PerpService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PerpService")
            .field("hyperliquid", &self.hyperliquid.is_some())
            .finish_non_exhaustive()
    }
}

fn level(l: &sentinel_providers::stream::perps::rest::HlLevel) -> PerpBookLevelDto {
    PerpBookLevelDto {
        px: l.px,
        sz: l.sz,
        n: Some(l.n),
    }
}

impl PerpService {
    pub(crate) fn new(clock: Arc<dyn HostClock>, hyperliquid: Option<HyperliquidRest>) -> Self {
        Self {
            clock,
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

    /// Answers `market.perp_detail`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn detail(
        self: &Arc<Self>,
        req: PerpDetailReq,
    ) -> Result<PerpDetailResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported venue, bad coin or as_of"))?;
        let coin = req.coin.clone();
        let mut resp = PerpDetailResp {
            venue: req.venue.clone(),
            coin: coin.clone(),
            refreshing: false,
            state: IndexRowState::Unavailable,
            reason: None,
            mark: None,
            oracle: None,
            mid: None,
            funding_rate: None,
            funding_interval_hours: None,
            funding_8h: None,
            funding_apr: None,
            premium: None,
            open_interest_base: None,
            open_interest_usd: None,
            prev_day_px: None,
            day_notional_volume: None,
            known_at: None,
            book_at: None,
            book_known_at: None,
            bids: Vec::new(),
            asks: Vec::new(),
            funding: Vec::new(),
            funding_known_at: None,
            trades: Vec::new(),
            trades_known_at: None,
        };
        if self.hyperliquid.is_none() {
            resp.reason = Some(NO_SOURCE.to_owned());
            return Ok(resp);
        }
        let mut progress = self.progress.subscribe();
        if self.maybe_refresh(&coin) && self.is_cold(&coin) {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold(&coin) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let cache = self.lock();
        let Some(c) = cache.coins.get(&coin) else {
            resp.state = IndexRowState::Pending;
            return Ok(resp);
        };
        resp.refreshing = c.refreshing;
        match &c.ctx {
            Some((ctx, at)) if *at <= as_of => {
                resp.state = IndexRowState::Live;
                resp.known_at = Some(rfc3339(*at));
                resp.mark = Some(ctx.mark);
                resp.oracle = ctx.oracle;
                resp.mid = ctx.mid;
                resp.premium = ctx.premium;
                resp.prev_day_px = ctx.prev_day_px;
                resp.day_notional_volume = ctx.day_notional_volume;
                if let Some(rate) = ctx.funding {
                    resp.funding_rate = Some(rate);
                    resp.funding_interval_hours = Some(HL_FUNDING_HOURS);
                    resp.funding_8h = Some(rate * 8.0 / HL_FUNDING_HOURS);
                    resp.funding_apr = Some(rate * 24.0 * 365.0 / HL_FUNDING_HOURS);
                }
                if let Some(oi) = ctx.open_interest {
                    resp.open_interest_base = Some(oi);
                    resp.open_interest_usd = Some(oi * ctx.mark);
                }
            }
            Some(_) => resp.reason = Some(NOT_KNOWN_AS_OF.to_owned()),
            None => match c.ctx_error {
                Some(code) => resp.reason = Some(code.to_owned()),
                None => resp.state = IndexRowState::Pending,
            },
        }
        if let Some((book, at)) = c.book.as_ref().filter(|(_, at)| *at <= as_of) {
            resp.book_known_at = Some(rfc3339(*at));
            resp.book_at = Timestamp::from_millisecond(book.time_ms).ok().map(rfc3339);
            resp.bids = book.bids.iter().take(MAX_BOOK_LEVELS).map(level).collect();
            resp.asks = book.asks.iter().take(MAX_BOOK_LEVELS).map(level).collect();
        }
        if let Some((trades, at)) = c.trades.as_ref().filter(|(_, at)| *at <= as_of) {
            resp.trades_known_at = Some(rfc3339(*at));
            resp.trades = trades
                .iter()
                // A trade is never later than its capture.
                .filter(|t| t.time_ms <= at.as_millisecond())
                .take(MAX_PERP_TRADES)
                .map(|t| PerpTradeDto {
                    at_ms: t.time_ms,
                    px: t.px,
                    sz: t.sz,
                    buy: t.buy,
                })
                .collect();
        }
        if let Some((funding, at)) = c.funding.as_ref().filter(|(_, at)| *at <= as_of) {
            resp.funding_known_at = Some(rfc3339(*at));
            let extra = funding.len().saturating_sub(MAX_FUNDING_POINTS);
            resp.funding = funding[extra..]
                .iter()
                .map(|f| FundingPointDto {
                    at_ms: f.time_ms,
                    rate: f.rate,
                    premium: f.premium,
                })
                .collect();
        }
        Ok(resp)
    }

    fn is_cold(&self, coin: &str) -> bool {
        let cache = self.lock();
        cache
            .coins
            .get(coin)
            .is_some_and(|c| c.refreshing && c.ctx.is_none() && c.ctx_error.is_none())
    }

    fn maybe_refresh(self: &Arc<Self>, coin: &str) -> bool {
        let now = self.clock.now();
        let due = {
            let mut cache = self.lock();
            let at = |next: Option<Timestamp>| next.is_none_or(|n| now >= n);
            let ctx_due = at(cache.next_ctx);
            if !cache.coins.contains_key(coin) && cache.coins.len() >= MAX_COINS {
                let stale = cache
                    .coins
                    .iter()
                    .filter(|(_, c)| !c.refreshing)
                    .min_by_key(|(_, c)| c.last_asked)
                    .map(|(k, _)| k.clone());
                if let Some(k) = stale {
                    cache.coins.remove(&k);
                }
            }
            let c = cache.coins.entry(coin.to_owned()).or_default();
            c.last_asked = Some(now);
            if c.refreshing {
                return false;
            }
            let due = Due {
                ctx: ctx_due || c.ctx.is_none(),
                book: at(c.next_book),
                trades: at(c.next_trades),
                funding: at(c.next_funding),
            };
            if !(due.ctx || due.book || due.trades || due.funding) {
                return false;
            }
            c.refreshing = true;
            if due.ctx {
                cache.next_ctx = Some(now + CTX_EVERY);
            }
            due
        };
        let this = Arc::clone(self);
        let coin = coin.to_owned();
        tokio::spawn(async move {
            this.refresh(&coin, due).await;
            if let Some(c) = this.lock().coins.get_mut(&coin) {
                c.refreshing = false;
            }
            this.bump();
        });
        true
    }

    async fn refresh(&self, coin: &str, due: Due) {
        let Some(hl) = &self.hyperliquid else { return };
        if due.ctx {
            let result = hl.meta_and_asset_ctxs().await;
            let now = self.clock.now();
            let mut cache = self.lock();
            match result {
                Ok(ctxs) => {
                    let by: HashMap<String, HlAssetCtx> =
                        ctxs.into_iter().map(|c| (c.coin.clone(), c)).collect();
                    for (name, c) in &mut cache.coins {
                        match by.get(name) {
                            Some(ctx) => {
                                c.ctx = Some((ctx.clone(), now));
                                c.ctx_error = None;
                            }
                            None => c.ctx_error = Some(UPSTREAM),
                        }
                    }
                }
                Err(e) => {
                    let code = provider_error_code(&e);
                    tracing::warn!(code, "perp: hyperliquid contexts failed");
                    if let Some(c) = cache.coins.get_mut(coin) {
                        c.ctx_error = Some(code);
                    }
                }
            }
            drop(cache);
            self.bump();
        }
        if due.book {
            let result = hl.l2_book(coin).await;
            let now = self.clock.now();
            if let Some(c) = self.lock().coins.get_mut(coin) {
                c.next_book = Some(now + BOOK_EVERY);
                match result {
                    Ok(book) => c.book = Some((book, now)),
                    Err(e) => {
                        tracing::warn!(code = provider_error_code(&e), "perp: l2Book failed");
                    }
                }
            }
        }
        if due.trades {
            let result = hl.recent_trades(coin).await;
            let now = self.clock.now();
            if let Some(c) = self.lock().coins.get_mut(coin) {
                c.next_trades = Some(now + TRADES_EVERY);
                match result {
                    Ok(trades) => c.trades = Some((trades, now)),
                    Err(e) => {
                        tracing::warn!(code = provider_error_code(&e), "perp: trades failed");
                    }
                }
            }
        }
        if due.funding {
            let start = self.clock.now() - FUNDING_LOOKBACK;
            let result = hl.funding_history(coin, start.as_millisecond()).await;
            let now = self.clock.now();
            if let Some(c) = self.lock().coins.get_mut(coin) {
                c.next_funding = Some(now + FUNDING_EVERY);
                match result {
                    Ok(points) => {
                        let points = points
                            .into_iter()
                            .filter(|p| p.time_ms <= now.as_millisecond())
                            .collect();
                        c.funding = Some((points, now));
                    }
                    Err(e) => {
                        tracing::warn!(code = provider_error_code(&e), "perp: funding failed");
                    }
                }
            }
        }
    }
}
