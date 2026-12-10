//! Prediction markets behind the Desktop-only `market.prediction` op (SPEC-0021
//! Amendment A7): `KALSHI` and `POLY` listings by category or search, a market's YES
//! book and its price history.
//!
//! Public, keyless, read-only venue REST ([`sentinel_providers::stream::prediction_rest`])
//! through each venue's registry gateway (manifest limiter, breaker, fetch gate), polled
//! only while a panel asks, in memory only (display references, never persisted or
//! shared):
//! * Polymarket: a listing (one Gamma request) every 2 min, a book every 5 s, a history
//!   every 5 min;
//! * Kalshi: one request per curated series of the category, per book or per history,
//!   on each request (no cache).
//!
//! Kalshi's Developer Agreement limits its data to a member's own use and bars storing
//! or sharing it, so Kalshi runs as **personal use** only while
//! `personal_use_sources_enabled` is on (the host grants its opt-in then; zero requests
//! otherwise), and SPEC-0036 Amendment A1 applies: Kalshi is fetched on demand for each
//! request and kept in no host cache (it lives only while the answer is built). Polymarket's public data is served always and labelled personal use as
//! `CRYP` does for venue data (SPEC-0021 A4.4).
//!
//! `PRED` (SPEC-0036, the unified board) is the `markets` view of the pseudo-venue
//! `all`: both venues' listings of one category in one ranking (24 h volume in US$
//! notional, Kalshi contracts × price), each row tagged with its venue and one source
//! block per venue. Kalshi joins only while its personal-use opt-in is on; nothing is
//! matched across venues (no cross-venue "same question" pairing).
//!
//! Rule D3: every piece carries its capture time; a piece captured after the request's
//! `as_of` is withheld (`NOT_KNOWN_AS_OF`).

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    IndexRowState, MonitorSourceDto, PredictionLevelDto, PredictionMarketDto, PredictionPointDto,
    PredictionReq, PredictionResp, INVALID_ARGUMENT, MAX_PREDICTION_LEVELS, MAX_PREDICTION_MARKETS,
    MAX_PREDICTION_POINTS, PREDICTION_ALL, UPSTREAM,
};
use sentinel_providers::stream::prediction_rest::{
    kalshi_series, polymarket_tag, KalshiRest, PolymarketRest, PredBook, PredMarket, PredPoint,
};

use super::keyed::{no_source, Keyed, Snap};
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const MARKETS_EVERY: SignedDuration = SignedDuration::from_secs(120);
const BOOK_EVERY: SignedDuration = SignedDuration::from_secs(5);
const HISTORY_EVERY: SignedDuration = SignedDuration::from_mins(5);
const RETRY: SignedDuration = SignedDuration::from_secs(30);
/// Polymarket events per listing.
const POLY_EVENTS: u32 = 60;

/// The `market.prediction` service.
pub struct PredictionService {
    clock: Arc<dyn HostClock>,
    kalshi: Option<KalshiRest>,
    polymarket: Option<PolymarketRest>,
    markets: Arc<Keyed<Vec<PredMarket>>>,
    books: Arc<Keyed<PredBook>>,
    history: Arc<Keyed<Vec<PredPoint>>>,
}

impl std::fmt::Debug for PredictionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PredictionService")
            .field("kalshi", &self.kalshi.is_some())
            .field("polymarket", &self.polymarket.is_some())
            .finish_non_exhaustive()
    }
}

/// Lowercase words of a query (empty = no filter).
fn words(query: Option<&str>) -> Vec<String> {
    query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|w| !w.is_empty())
        .take(8)
        .collect()
}

fn matches(m: &PredMarket, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {}",
        m.event_title.to_lowercase(),
        m.outcome.to_lowercase(),
        m.category.as_deref().unwrap_or_default().to_lowercase()
    );
    terms.iter().all(|t| hay.contains(t.as_str()))
}

fn market_dto(m: &PredMarket, venue: &str) -> PredictionMarketDto {
    let kalshi = venue == "kalshi";
    // Kalshi volumes are contracts of US$1 notional, traded at the contract price.
    let volume_24h_usd = if kalshi {
        m.volume_24h
            .zip(m.last.or(m.probability))
            .map(|(v, p)| v * p)
    } else {
        m.volume_24h
    };
    let unit = if kalshi { "contracts" } else { "usd" };
    PredictionMarketDto {
        event_id: m.event_id.clone(),
        event_title: m.event_title.clone(),
        market_id: m.market_id.clone(),
        outcome: m.outcome.clone(),
        category: m.category.clone(),
        probability: m.probability,
        bid: m.bid,
        ask: m.ask,
        last: m.last,
        change_24h: m.change_24h,
        volume: m.volume,
        volume_24h: m.volume_24h,
        liquidity: m.liquidity,
        open_interest: m.open_interest,
        volume_unit: unit.to_owned(),
        close_time: m.close_time.map(rfc3339),
        url: m.url.clone(),
        book_key: m.book_key.clone(),
        venue: Some(venue.to_owned()),
        volume_24h_usd: volume_24h_usd.filter(|v| v.is_finite()),
    }
}

/// The board's overall source: the live venues (freshest capture), else the first block.
fn overall(venues: &[MonitorSourceDto]) -> Option<MonitorSourceDto> {
    let live: Vec<&MonitorSourceDto> = venues
        .iter()
        .filter(|v| v.state == IndexRowState::Live)
        .collect();
    let Some(best) = live.iter().max_by(|a, b| a.known_at.cmp(&b.known_at)) else {
        return venues.first().cloned();
    };
    let mut out = (*best).clone();
    out.source = Some(
        live.iter()
            .filter_map(|v| v.source.clone())
            .collect::<Vec<_>>()
            .join("+"),
    );
    Some(out)
}

fn levels(side: &[(f64, f64)]) -> Vec<PredictionLevelDto> {
    side.iter()
        .take(MAX_PREDICTION_LEVELS)
        .map(|(price, size)| PredictionLevelDto {
            price: *price,
            size: *size,
        })
        .collect()
}

impl PredictionService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        kalshi: Option<KalshiRest>,
        polymarket: Option<PolymarketRest>,
    ) -> Self {
        Self {
            markets: Keyed::new(Arc::clone(&clock), MARKETS_EVERY, RETRY, 32),
            books: Keyed::new(Arc::clone(&clock), BOOK_EVERY, RETRY, 16),
            history: Keyed::new(Arc::clone(&clock), HISTORY_EVERY, RETRY, 32),
            clock,
            kalshi,
            polymarket,
        }
    }

    /// Answers `market.prediction`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn query(
        self: &Arc<Self>,
        req: PredictionReq,
    ) -> Result<PredictionResp, (&'static str, &'static str)> {
        let as_of = req.validate().map_err(|_| {
            (
                INVALID_ARGUMENT,
                "unsupported venue, view, key, category or range, or bad as_of",
            )
        })?;
        let venue = req.venue.as_str();
        let mut resp = PredictionResp {
            venue: req.venue.clone(),
            view: req.view.clone(),
            refreshing: false,
            source: no_source(venue, true),
            category: None,
            markets: Vec::new(),
            bids: Vec::new(),
            asks: Vec::new(),
            history: Vec::new(),
            venues: Vec::new(),
        };
        if venue == PREDICTION_ALL {
            self.board(&mut resp, &req, as_of).await;
            return Ok(resp);
        }
        let enabled = match venue {
            "kalshi" => self.kalshi.is_some(),
            _ => self.polymarket.is_some(),
        };
        if !enabled {
            return Ok(resp);
        }
        let key = req.key.clone().unwrap_or_default();
        match req.view.as_str() {
            "markets" => {
                let category = req
                    .category
                    .clone()
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| "TOP".to_owned());
                let terms = words(req.query.as_deref());
                let snap = self.listing(venue, &category, &terms).await;
                resp.category = Some(category);
                self.fill(&mut resp, &snap, as_of, |resp, rows| {
                    let mut rows: Vec<&PredMarket> =
                        rows.iter().filter(|m| matches(m, &terms)).collect();
                    rows.sort_by(|a, b| {
                        b.volume_24h
                            .unwrap_or(0.0)
                            .total_cmp(&a.volume_24h.unwrap_or(0.0))
                    });
                    resp.markets = rows
                        .into_iter()
                        .take(MAX_PREDICTION_MARKETS)
                        .map(|m| market_dto(m, venue))
                        .collect();
                });
            }
            "book" => {
                let snap = self.book(venue, &key).await;
                self.fill(&mut resp, &snap, as_of, |resp, book| {
                    resp.bids = levels(&book.bids);
                    resp.asks = levels(&book.asks);
                });
            }
            _ => {
                let range = req
                    .range
                    .clone()
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| "1M".to_owned());
                let snap = self.prices(venue, &key, &range).await;
                self.fill(&mut resp, &snap, as_of, |resp, points| {
                    let cut = as_of.as_second();
                    let visible: Vec<&PredPoint> =
                        points.iter().filter(|(at, _)| *at <= cut).collect();
                    let extra = visible.len().saturating_sub(MAX_PREDICTION_POINTS);
                    resp.history = visible[extra..]
                        .iter()
                        .map(|(at, p)| PredictionPointDto {
                            at: *at,
                            probability: *p,
                        })
                        .collect();
                });
            }
        }
        Ok(resp)
    }

    /// `PRED`: both venues' listings of one category, ranked by 24 h US$ volume.
    async fn board(
        self: &Arc<Self>,
        resp: &mut PredictionResp,
        req: &PredictionReq,
        as_of: Timestamp,
    ) {
        let category = req
            .category
            .clone()
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "TOP".to_owned());
        let terms = words(req.query.as_deref());
        let kalshi = async {
            match self.kalshi {
                Some(_) => Some(self.listing("kalshi", &category, &terms).await),
                None => None,
            }
        };
        let poly = async {
            match self.polymarket {
                Some(_) => Some(self.listing("polymarket", &category, &terms).await),
                None => None,
            }
        };
        let (k, p) = tokio::join!(kalshi, poly);
        let mut rows: Vec<PredictionMarketDto> = Vec::new();
        for (venue, snap) in [("polymarket", p), ("kalshi", k)] {
            let Some(snap) = snap else {
                resp.venues.push(no_source(venue, true));
                continue;
            };
            resp.refreshing |= snap.refreshing;
            resp.venues.push(snap.source(as_of, venue, true));
            if let Some((value, _)) = snap.visible(as_of) {
                rows.extend(
                    value
                        .iter()
                        .filter(|m| matches(m, &terms))
                        .map(|m| market_dto(m, venue)),
                );
            }
        }
        rows.sort_by(|a, b| {
            b.volume_24h_usd
                .unwrap_or(0.0)
                .total_cmp(&a.volume_24h_usd.unwrap_or(0.0))
        });
        rows.truncate(MAX_PREDICTION_MARKETS);
        resp.markets = rows;
        resp.category = Some(category);
        if let Some(src) = overall(&resp.venues) {
            resp.source = src;
        }
    }

    fn fill<V>(
        &self,
        resp: &mut PredictionResp,
        snap: &Snap<V>,
        as_of: Timestamp,
        apply: impl FnOnce(&mut PredictionResp, &V),
    ) {
        resp.refreshing = snap.refreshing;
        resp.source = snap.source(as_of, &resp.venue, true);
        if let Some((value, _)) = snap.visible(as_of) {
            apply(resp, value);
        }
    }

    async fn listing(
        self: &Arc<Self>,
        venue: &str,
        category: &str,
        terms: &[String],
    ) -> Snap<Vec<PredMarket>> {
        if venue == "kalshi" {
            // Kalshi has no text search: a query filters the category's rows. On demand,
            // no cache (SPEC-0036 A1).
            let Some(k) = self.kalshi.clone() else {
                return self.direct(async { Err(UPSTREAM) }).await;
            };
            let series = kalshi_series(category);
            return self
                .direct(async move {
                    let mut rows = Vec::new();
                    let mut failed = None;
                    for s in series {
                        match k.series_events(s).await {
                            Ok(r) => rows.extend(r),
                            Err(e) => failed = Some(provider_error_code(&e)),
                        }
                    }
                    match failed {
                        Some(code) if rows.is_empty() && !series.is_empty() => Err(code),
                        _ => Ok(rows),
                    }
                })
                .await;
        }
        let poly = self.polymarket.clone();
        let tag = polymarket_tag(category);
        let q = terms.join(" ");
        let key = if q.is_empty() {
            format!("polymarket:{category}")
        } else {
            format!("polymarket:search:{q}")
        };
        self.markets
            .get(&key, move || async move {
                let Some(p) = poly else { return Err(UPSTREAM) };
                let result = if q.is_empty() {
                    p.top_events(tag, POLY_EVENTS).await
                } else {
                    p.search(&q, 30).await
                };
                result.map_err(|e| provider_error_code(&e))
            })
            .await
    }

    async fn book(self: &Arc<Self>, venue: &str, key: &str) -> Snap<PredBook> {
        if venue == "kalshi" {
            let kalshi = self.kalshi.clone();
            return self
                .direct(async move {
                    let Some(k) = kalshi else {
                        return Err(UPSTREAM);
                    };
                    k.orderbook(key).await.map_err(|e| provider_error_code(&e))
                })
                .await;
        }
        let poly = self.polymarket.clone();
        let key_owned = key.to_owned();
        self.books
            .get(&format!("{venue}:{key}"), move || async move {
                let Some(p) = poly else { return Err(UPSTREAM) };
                p.book(&key_owned)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await
    }

    async fn prices(self: &Arc<Self>, venue: &str, key: &str, range: &str) -> Snap<Vec<PredPoint>> {
        if venue == "kalshi" {
            let kalshi = self.kalshi.clone();
            let now = self.clock.now();
            return self
                .direct(async move {
                    let Some(k) = kalshi else {
                        return Err(UPSTREAM);
                    };
                    k.history(key, range, now)
                        .await
                        .map_err(|e| provider_error_code(&e))
                })
                .await;
        }
        let poly = self.polymarket.clone();
        let (key_owned, range_owned) = (key.to_owned(), range.to_owned());
        self.history
            .get(&format!("{venue}:{key}:{range}"), move || async move {
                let Some(p) = poly else { return Err(UPSTREAM) };
                p.history(&key_owned, &range_owned)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await
    }

    /// One uncached fetch (Kalshi, SPEC-0036 A1): the value lives only in this answer.
    async fn direct<V>(
        &self,
        fetch: impl std::future::Future<Output = Result<V, &'static str>>,
    ) -> Snap<V> {
        match fetch.await {
            Ok(v) => Snap {
                value: Some((Arc::new(v), self.clock.now())),
                error: None,
                refreshing: false,
            },
            Err(code) => Snap {
                value: None,
                error: Some(code),
                refreshing: false,
            },
        }
    }
}
