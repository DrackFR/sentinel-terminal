//! Polymarket connector (SPEC-0007 §4.2): CLOB market WebSocket, CLOB REST `/book`
//! resync, Gamma discovery and the Data API **`/v2`** only.
//!
//! | Polymarket event   | Published as                                         |
//! |--------------------|------------------------------------------------------|
//! | `book`             | `BookSnapshot`                                       |
//! | `price_change`     | `BookDelta`                                          |
//! | `last_trade_price` | `Trade` on `prediction:trade:polymarket:<token>`     |
//! | `tick_size_change` | updates the tick grid                                |
//! | `best_bid_ask`     | top-of-book check against the local book, no publish |
//! | `market_resolved`  | `Status(Closed)` and unsubscribe                     |
//!
//! `best_bid_ask` is a consistency check only and is **never published**, whether or
//! not the top changed: `book` and `price_change` are authoritative for L2, and a
//! synthetic top-of-book level would invent sizes. A disagreement only bumps
//! `SupervisorStats::top_of_book_mismatches` (spec erratum tracked in #29).
//!
//! Prices are probabilities in `[0, 1]`. A REST `/book` resync runs on every reconnect
//! (the channel has no replay); a `/book` 404 means the market is resolved, so the
//! instrument is closed and never retried. The client sends a text `PING` every 10 s.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::{
    BookSide, DataHubPublisher, DataHubTopic, InstrumentKey, ProviderId, TradeSide, TradeTick,
    VenueInstrumentKey, VenueSymbol,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{BoxFuture, GatewayRequest, HttpGateway};
use crate::official::clock::Clock;
use crate::rate_limit::RateLimiter;
use crate::stream::book::{LevelChange, SizeUpdate};
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{parse_decimal, TickRule, Units};
use crate::stream::ws_supervisor::{
    BookFrame, DeltaFrame, FrameKind, Heartbeat, InstrumentSpec, SeqRule, SnapshotOutcome,
    Supervisor, SupervisorConfig, VenueAdapter, VenueEvent, WsConnector, WsRequest,
};

/// Provider id.
pub const VENUE: &str = "polymarket";
/// Client heartbeat period.
pub const PING_EVERY: Duration = Duration::from_secs(10);
/// Client heartbeat payload (the `PONG` reply is not a data frame).
pub const PING: &str = "PING";
/// Default tick grid until `/book` or `tick_size_change` says otherwise.
pub const DEFAULT_TICK: f64 = 0.01;
/// CLOB `/book` budget: 1,500 requests per 10 s.
pub const CLOB_BOOK_REQUESTS_PER_10S: u32 = 1_500;
/// Gamma `/markets` budget: 300 requests per 10 s.
pub const GAMMA_REQUESTS_PER_10S: u32 = 300;
/// Data API budget: 800 requests per 10 s.
pub const DATA_API_REQUESTS_PER_10S: u32 = 800;
/// p95 latency above which the latency-adaptive pacers back off.
pub const LATENCY_THRESHOLD: Duration = Duration::from_secs(2);

/// Base URLs. Tests override them with loopback URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolymarketEndpoints {
    /// Gamma discovery API.
    pub gamma: String,
    /// CLOB REST API.
    pub clob: String,
    /// CLOB market WebSocket.
    pub ws: String,
    /// Data API base; must end with `/v2` (`/v1` returns HTTP 410).
    pub data_api: String,
}

impl PolymarketEndpoints {
    /// Production endpoints.
    #[must_use]
    pub fn production() -> Self {
        Self {
            gamma: "https://gamma-api.polymarket.com".into(),
            clob: "https://clob.polymarket.com".into(),
            ws: "wss://ws-subscriptions-clob.polymarket.com/ws/market".into(),
            data_api: "https://data-api.polymarket.com/v2".into(),
        }
    }
}

fn is_v1(segment: &str) -> bool {
    segment.eq_ignore_ascii_case("v1")
}

/// Builds every Data API URL: `<data_api /v2 base>/<path>`. Any `v1` segment, and any
/// base that does not end in `/v2`, is rejected.
pub fn data_api_url(endpoints: &PolymarketEndpoints, path: &str) -> Result<String, StreamError> {
    let base = endpoints.data_api.trim_end_matches('/');
    if !base.ends_with("/v2") || base.split('/').any(is_v1) {
        return Err(StreamError::protocol(VENUE, "data api base must be /v2"));
    }
    let path = path.trim_start_matches('/');
    let route = path.split(['?', '#']).next().unwrap_or("");
    if route.split('/').any(|s| is_v1(s) || s == "..") || route.is_empty() {
        return Err(StreamError::protocol(
            VENUE,
            "data api path must not use /v1",
        ));
    }
    Ok(format!("{base}/{path}"))
}

/// Latency-adaptive pacer for `per_10s` requests per 10 s.
pub fn latency_limiter(per_10s: u32) -> Result<RateLimiter, ProviderError> {
    RateLimiter::latency_adaptive(Duration::from_secs(10) / per_10s.max(1), LATENCY_THRESHOLD)
}

/// The three REST gateways (separate budgets).
#[derive(Debug, Clone)]
pub struct PolymarketGateways {
    /// CLOB `/book`.
    pub clob: HttpGateway,
    /// Gamma `/markets`.
    pub gamma: HttpGateway,
    /// Data API `/v2`.
    pub data: HttpGateway,
}

impl PolymarketGateways {
    /// Production gateways (each with its own latency-adaptive limiter).
    pub fn production() -> Result<Self, ProviderError> {
        Ok(Self {
            clob: HttpGateway::new(latency_limiter(CLOB_BOOK_REQUESTS_PER_10S)?)?,
            gamma: HttpGateway::new(latency_limiter(GAMMA_REQUESTS_PER_10S)?)?,
            data: HttpGateway::new(latency_limiter(DATA_API_REQUESTS_PER_10S)?)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IdList {
    Array(Vec<String>),
    /// Legacy markets carry a JSON-encoded string (with escapes, so never borrowed).
    Encoded(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GammaMarket<'a> {
    #[serde(default, borrow)]
    version: Option<&'a str>,
    #[serde(default)]
    position_ids: Option<IdList>,
    #[serde(default)]
    clob_token_ids: Option<IdList>,
}

fn id_list(list: IdList) -> Result<Vec<String>, StreamError> {
    match list {
        IdList::Array(v) => Ok(v),
        IdList::Encoded(s) => sonic_rs::from_str::<Vec<String>>(&s)
            .map_err(|_| StreamError::protocol(VENUE, "malformed token id list")),
    }
}

/// Resolves the CLOB token ids of the markets of a Gamma `/markets` response. Both
/// `version = "v2"` markets (`positionIds`) and legacy markets (`clobTokenIds`, a
/// JSON-encoded string) resolve to the same CLOB token-id [`VenueSymbol`]s.
pub fn resolve_token_ids(gamma_markets_json: &str) -> Result<Vec<VenueSymbol>, StreamError> {
    let markets: Vec<GammaMarket<'_>> = sonic_rs::from_str(gamma_markets_json)
        .map_err(|_| StreamError::protocol(VENUE, "malformed gamma markets"))?;
    let mut out = Vec::new();
    for m in markets {
        let ids = match (m.version, m.position_ids, m.clob_token_ids) {
            (Some("v2"), Some(ids), _) | (_, Some(ids), None) | (_, None, Some(ids)) => {
                id_list(ids)?
            }
            (_, Some(_), Some(legacy)) => id_list(legacy)?,
            (_, None, None) => {
                return Err(StreamError::protocol(VENUE, "market has no token ids"));
            }
        };
        for id in ids {
            out.push(VenueSymbol::new(id)?);
        }
    }
    Ok(out)
}

/// Discovers the token ids of a market slug through Gamma.
pub async fn discover_market(
    gamma: &HttpGateway,
    endpoints: &PolymarketEndpoints,
    slug: &str,
) -> Result<Vec<VenueSymbol>, StreamError> {
    let url = format!("{}/markets", endpoints.gamma.trim_end_matches('/'));
    let req = GatewayRequest::new(VENUE, &url)?.with_query("slug", slug);
    let resp = gamma.get(&req).await?;
    let text = std::str::from_utf8(&resp.body)
        .map_err(|_| StreamError::protocol(VENUE, "gamma body is not utf-8"))?;
    resolve_token_ids(text)
}

#[derive(Deserialize)]
struct Level<'a> {
    #[serde(borrow)]
    price: &'a str,
    #[serde(borrow)]
    size: &'a str,
}

#[derive(Deserialize)]
struct RestBook<'a> {
    #[serde(borrow)]
    timestamp: Option<&'a str>,
    #[serde(default, borrow)]
    bids: Vec<Level<'a>>,
    #[serde(default, borrow)]
    asks: Vec<Level<'a>>,
    #[serde(default, borrow)]
    tick_size: Option<&'a str>,
}

fn levels(levels: &[Level<'_>]) -> Result<Vec<(f64, f64)>, StreamError> {
    levels
        .iter()
        .map(|l| {
            Ok((
                parse_decimal(VENUE, l.price)?,
                parse_decimal(VENUE, l.size)?,
            ))
        })
        .collect()
}

fn ms_to_ns(text: &str) -> Result<i64, StreamError> {
    text.parse::<i64>()
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000))
        .ok_or_else(|| StreamError::protocol(VENUE, "malformed timestamp"))
}

/// Parses a CLOB REST `/book` body into a snapshot with its tick grid.
pub fn parse_rest_book(body: &str) -> Result<SnapshotOutcome, StreamError> {
    let book: RestBook<'_> =
        sonic_rs::from_str(body).map_err(|_| StreamError::protocol(VENUE, "malformed /book"))?;
    let frame = BookFrame {
        timestamp_ns: ms_to_ns(book.timestamp.unwrap_or("0"))?,
        sequence: 0,
        bids: levels(&book.bids)?,
        asks: levels(&book.asks)?,
    };
    match book.tick_size {
        Some(t) => Ok(SnapshotOutcome::BookWithTick {
            frame,
            tick: TickRule::Fixed {
                tick: parse_decimal(VENUE, t)?,
            },
        }),
        None => Ok(SnapshotOutcome::Book(frame)),
    }
}

/// Fetches `/book?token_id=<id>`; HTTP 404 means the market is resolved.
pub async fn fetch_book(
    clob: &HttpGateway,
    endpoints: &PolymarketEndpoints,
    token_id: &str,
) -> Result<SnapshotOutcome, StreamError> {
    let url = format!("{}/book", endpoints.clob.trim_end_matches('/'));
    let req = GatewayRequest::new(VENUE, &url)?.with_query("token_id", token_id);
    match clob.get(&req).await {
        Ok(resp) => {
            let text = std::str::from_utf8(&resp.body)
                .map_err(|_| StreamError::protocol(VENUE, "/book body is not utf-8"))?;
            parse_rest_book(text)
        }
        Err(ProviderError::Status { status: 404, .. }) => Ok(SnapshotOutcome::Closed),
        Err(err) => Err(err.into()),
    }
}

#[derive(Deserialize)]
struct Change<'a> {
    #[serde(default, borrow)]
    asset_id: Option<&'a str>,
    #[serde(borrow)]
    price: &'a str,
    #[serde(borrow)]
    size: &'a str,
    #[serde(borrow)]
    side: &'a str,
}

#[derive(Deserialize)]
struct WsEvent<'a> {
    #[serde(default, borrow)]
    event_type: Option<&'a str>,
    #[serde(default, borrow)]
    asset_id: Option<&'a str>,
    #[serde(default, borrow)]
    timestamp: Option<&'a str>,
    #[serde(default, borrow)]
    bids: Vec<Level<'a>>,
    #[serde(default, borrow)]
    asks: Vec<Level<'a>>,
    #[serde(default, borrow)]
    price_changes: Vec<Change<'a>>,
    #[serde(default, borrow)]
    changes: Vec<Change<'a>>,
    #[serde(default, borrow)]
    price: Option<&'a str>,
    #[serde(default, borrow)]
    size: Option<&'a str>,
    #[serde(default, borrow)]
    side: Option<&'a str>,
    #[serde(default, borrow)]
    new_tick_size: Option<&'a str>,
    #[serde(default, borrow)]
    best_bid: Option<&'a str>,
    #[serde(default, borrow)]
    best_ask: Option<&'a str>,
    #[serde(default, borrow)]
    assets_ids: Vec<&'a str>,
}

fn book_side(side: &str) -> Result<BookSide, StreamError> {
    match side {
        "BUY" | "buy" => Ok(BookSide::Bid),
        "SELL" | "sell" => Ok(BookSide::Ask),
        _ => Err(StreamError::protocol(VENUE, "unknown side")),
    }
}

fn opt_decimal(v: Option<&str>) -> Result<Option<f64>, StreamError> {
    v.filter(|s| !s.is_empty())
        .map(|s| parse_decimal(VENUE, s))
        .transpose()
}

/// Polymarket CLOB market-channel adapter.
#[derive(Debug)]
pub struct PolymarketAdapter {
    provider: ProviderId,
    endpoints: PolymarketEndpoints,
    clob: HttpGateway,
    specs: Vec<InstrumentSpec>,
    tokens: Vec<String>,
    by_token: HashMap<String, usize>,
}

impl PolymarketAdapter {
    /// Adapter for CLOB token ids, resolved once into `prediction:*` topics (Rule D1).
    pub fn new(
        token_ids: &[VenueSymbol],
        endpoints: PolymarketEndpoints,
        clob: HttpGateway,
    ) -> Result<Self, StreamError> {
        let provider = ProviderId::new(VENUE)?;
        let mut specs = Vec::new();
        let mut tokens = Vec::new();
        let mut by_token = HashMap::new();
        for symbol in token_ids {
            if by_token.contains_key(symbol.as_str()) {
                continue;
            }
            let key = VenueInstrumentKey::new(provider.clone(), symbol.clone());
            by_token.insert(symbol.as_str().to_owned(), specs.len());
            tokens.push(symbol.as_str().to_owned());
            specs.push(InstrumentSpec {
                key: InstrumentKey::Venue(key.clone()),
                topics: [
                    Some(DataHubTopic::PredictionBook(key.clone())),
                    Some(DataHubTopic::PredictionTrade(key)),
                    None,
                ],
                units: Units::identity(),
                tick: TickRule::Fixed { tick: DEFAULT_TICK },
            });
        }
        Ok(Self {
            provider,
            endpoints,
            clob,
            specs,
            tokens,
            by_token,
        })
    }

    fn idx(&self, asset_id: Option<&str>) -> Option<usize> {
        asset_id.and_then(|a| self.by_token.get(a).copied())
    }

    fn on_event(
        &self,
        ev: WsEvent<'_>,
        out: &mut Vec<VenueEvent>,
    ) -> Result<FrameKind, StreamError> {
        let ts = ev.timestamp.map(ms_to_ns).transpose()?;
        let data = FrameKind::Data { event_time_ns: ts };
        let timestamp_ns = ts.unwrap_or(0);
        match ev.event_type.unwrap_or("") {
            "book" => {
                if let Some(idx) = self.idx(ev.asset_id) {
                    out.push(VenueEvent::Snapshot {
                        idx,
                        frame: BookFrame {
                            timestamp_ns,
                            sequence: 0,
                            bids: levels(&ev.bids)?,
                            asks: levels(&ev.asks)?,
                        },
                    });
                }
                Ok(data)
            }
            "price_change" => {
                let mut per_asset: Vec<(usize, Vec<LevelChange>)> = Vec::new();
                let legacy = ev.asset_id;
                for c in ev.price_changes.iter().chain(ev.changes.iter()) {
                    let Some(idx) = self.idx(c.asset_id.or(legacy)) else {
                        continue;
                    };
                    let change = LevelChange {
                        side: book_side(c.side)?,
                        price: parse_decimal(VENUE, c.price)?,
                        size: SizeUpdate::Absolute(parse_decimal(VENUE, c.size)?),
                    };
                    match per_asset.iter_mut().find(|(i, _)| *i == idx) {
                        Some((_, v)) => v.push(change),
                        None => per_asset.push((idx, vec![change])),
                    }
                }
                for (idx, changes) in per_asset {
                    out.push(VenueEvent::Delta {
                        idx,
                        frame: DeltaFrame {
                            timestamp_ns,
                            first_seq: 0,
                            last_seq: 0,
                            prev_seq: None,
                            changes,
                        },
                    });
                }
                Ok(data)
            }
            "last_trade_price" => {
                if let Some(idx) = self.idx(ev.asset_id) {
                    let (Some(price), Some(size)) = (ev.price, ev.size) else {
                        return Err(StreamError::protocol(VENUE, "trade without price/size"));
                    };
                    let aggressor = match ev.side {
                        Some("BUY") => TradeSide::Buy,
                        Some("SELL") => TradeSide::Sell,
                        _ => TradeSide::Unknown,
                    };
                    out.push(VenueEvent::Trade {
                        idx,
                        trade: TradeTick {
                            instrument: self.specs[idx].key.clone(),
                            timestamp_ns,
                            price: parse_decimal(VENUE, price)?,
                            size: parse_decimal(VENUE, size)?,
                            aggressor,
                            is_liquidation: false,
                            trade_id: None,
                        },
                    });
                }
                Ok(data)
            }
            "tick_size_change" => {
                if let (Some(idx), Some(tick)) = (self.idx(ev.asset_id), ev.new_tick_size) {
                    let rule = TickRule::Fixed {
                        tick: parse_decimal(VENUE, tick)?,
                    };
                    rule.validate(VENUE)?;
                    out.push(VenueEvent::Tick { idx, rule });
                }
                Ok(data)
            }
            "best_bid_ask" => {
                // Consistency probe against the local book; never published.
                if let Some(idx) = self.idx(ev.asset_id) {
                    out.push(VenueEvent::TopOfBook {
                        idx,
                        bid: opt_decimal(ev.best_bid)?,
                        ask: opt_decimal(ev.best_ask)?,
                    });
                }
                Ok(data)
            }
            "market_resolved" => {
                for asset in ev.assets_ids.iter().copied().chain(ev.asset_id) {
                    if let Some(idx) = self.idx(Some(asset)) {
                        out.push(VenueEvent::Closed { idx });
                    }
                }
                Ok(data)
            }
            _ => Ok(FrameKind::Control),
        }
    }
}

impl VenueAdapter for PolymarketAdapter {
    fn venue(&self) -> &'static str {
        VENUE
    }

    fn provider(&self) -> &ProviderId {
        &self.provider
    }

    fn instruments(&self) -> &[InstrumentSpec] {
        &self.specs
    }

    fn request(&self) -> Result<WsRequest, StreamError> {
        WsRequest::new(&self.endpoints.ws)
    }

    fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
        let ids: Vec<&str> = self
            .tokens
            .iter()
            .zip(active)
            .filter(|(_, a)| **a)
            .map(|(t, _)| t.as_str())
            .collect();
        let list = sonic_rs::to_string(&ids).unwrap_or_else(|_| "[]".into());
        vec![format!(
            r#"{{"assets_ids":{list},"type":"market","custom_feature_enabled":true}}"#
        )]
    }

    fn unsubscribe_frames(&self, idx: usize) -> Vec<String> {
        self.tokens
            .get(idx)
            .and_then(|t| sonic_rs::to_string(&[t]).ok())
            .map(|list| {
                vec![format!(
                    r#"{{"assets_ids":{list},"operation":"unsubscribe"}}"#
                )]
            })
            .unwrap_or_default()
    }

    fn heartbeat(&self) -> Heartbeat {
        Heartbeat::ClientText {
            every: PING_EVERY,
            payload: PING,
        }
    }

    fn seq_rule(&self) -> SeqRule {
        SeqRule::Unsequenced
    }

    fn rest_resync(&self) -> bool {
        true
    }

    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError> {
        let trimmed = text.trim_start();
        if trimmed.eq_ignore_ascii_case("PONG") || trimmed.is_empty() {
            return Ok(FrameKind::Control);
        }
        if trimmed.starts_with('[') {
            let events: Vec<WsEvent<'_>> = sonic_rs::from_str(trimmed)
                .map_err(|_| StreamError::protocol(VENUE, "malformed event array"))?;
            let mut kind = FrameKind::Control;
            for ev in events {
                if let FrameKind::Data { event_time_ns } = self.on_event(ev, out)? {
                    kind = FrameKind::Data {
                        event_time_ns: event_time_ns.or(match kind {
                            FrameKind::Data { event_time_ns } => event_time_ns,
                            FrameKind::Control => None,
                        }),
                    };
                }
            }
            Ok(kind)
        } else {
            let ev: WsEvent<'_> = sonic_rs::from_str(trimmed)
                .map_err(|_| StreamError::protocol(VENUE, "malformed event"))?;
            self.on_event(ev, out)
        }
    }

    fn fetch_snapshot(
        &self,
        idx: usize,
    ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
        let token = self.tokens.get(idx)?.clone();
        let clob = self.clob.clone();
        let endpoints = self.endpoints.clone();
        Some(Box::pin(async move {
            fetch_book(&clob, &endpoints, &token).await
        }))
    }
}

/// Builds the Polymarket supervisor for `token_ids`, publishing through `publisher`.
pub fn supervisor<P: DataHubPublisher + Send + Sync>(
    token_ids: &[VenueSymbol],
    endpoints: PolymarketEndpoints,
    clob: HttpGateway,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    clock: Arc<dyn Clock>,
) -> Result<Supervisor<PolymarketAdapter, P>, StreamError> {
    let adapter = PolymarketAdapter::new(token_ids, endpoints, clob)?;
    Ok(Supervisor::new(
        adapter,
        publisher,
        connector,
        clock,
        SupervisorConfig::default(),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use std::sync::Arc;

    use sentinel_core::{FreshnessBadge, MarketTickEnvelope, MarketTickPayload, StreamState};

    use super::*;
    use crate::http::{RawResponse, ScriptedTransport};
    use crate::official::clock::FixedClock;
    use crate::stream::test_support::CapturingPublisher;
    use crate::stream::ws_supervisor::testing::{accept, duplex_connector};
    use crate::stream::ws_supervisor::TungsteniteConnector;

    const YES: &str =
        "7000000000000000000000000000000000000000000000000000000000000000000000000001";
    const NO: &str = "7000000000000000000000000000000000000000000000000000000000000000000000000002";
    const REST_BOOK: &str = include_str!("../fixtures/polymarket/rest_book.json");
    const WS_FRAMES: &str = include_str!("../fixtures/polymarket/ws_frames.jsonl");
    const GAMMA_LEGACY: &str = include_str!("../fixtures/polymarket/gamma_market_legacy.json");
    const GAMMA_V2: &str = include_str!("../fixtures/polymarket/gamma_market_v2.json");

    fn endpoints() -> PolymarketEndpoints {
        PolymarketEndpoints {
            gamma: "https://gamma.loopback.test".into(),
            clob: "https://clob.loopback.test".into(),
            ws: "ws://ws.loopback.test/ws/market".into(),
            data_api: "https://data.loopback.test/v2".into(),
        }
    }

    fn gateway(t: &ScriptedTransport) -> HttpGateway {
        HttpGateway::with_transport(
            Arc::new(t.clone()),
            latency_limiter(CLOB_BOOK_REQUESTS_PER_10S).unwrap(),
        )
    }

    fn clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock("2026-12-07T00:00:01Z".parse().unwrap()))
    }

    fn token(id: &str) -> VenueSymbol {
        VenueSymbol::new(id).unwrap()
    }

    #[test]
    fn data_api_paths_are_v2_only() {
        let ep = PolymarketEndpoints::production();
        for path in [
            "trades",
            "/positions?user=0xabc",
            "holders",
            "activity/recent",
        ] {
            let url = data_api_url(&ep, path).unwrap();
            assert!(
                url.starts_with("https://data-api.polymarket.com/v2/"),
                "{url}"
            );
            assert!(!url.contains("/v1/") && !url.ends_with("/v1"), "{url}");
        }
        for bad in ["v1/trades", "/v1", "x/V1/y", "../v1/trades", ""] {
            assert!(data_api_url(&ep, bad).is_err(), "{bad}");
        }
        let mut legacy = ep.clone();
        legacy.data_api = "https://data-api.polymarket.com/v1".into();
        assert!(data_api_url(&legacy, "trades").is_err());
        legacy.data_api = "https://data-api.polymarket.com".into();
        assert!(data_api_url(&legacy, "trades").is_err());
    }

    #[test]
    fn legacy_and_v2_markets_resolve_to_the_same_token_ids() {
        let legacy = resolve_token_ids(GAMMA_LEGACY).unwrap();
        let v2 = resolve_token_ids(GAMMA_V2).unwrap();
        assert_eq!(legacy, v2);
        assert_eq!(legacy, [token(YES), token(NO)]);
        assert!(resolve_token_ids(r#"[{"id":"1"}]"#).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn discovery_goes_through_the_gamma_gateway() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok(GAMMA_LEGACY));
        let gw = gateway(&t);
        let ids = discover_market(&gw, &endpoints(), "synthetic-market")
            .await
            .unwrap();
        assert_eq!(ids.len(), 2);
        let url = t.requests()[0].url.to_string();
        assert_eq!(
            url,
            "https://gamma.loopback.test/markets?slug=synthetic-market"
        );
    }

    #[test]
    fn fixture_frames_map_to_the_event_table() {
        let mut a = PolymarketAdapter::new(
            &[token(YES)],
            endpoints(),
            gateway(&ScriptedTransport::new()),
        )
        .unwrap();
        let mut out = Vec::new();
        let kinds: Vec<FrameKind> = WS_FRAMES
            .lines()
            .map(|l| a.parse(l, &mut out).unwrap())
            .collect();
        assert!(kinds.iter().all(|k| matches!(
            k,
            FrameKind::Data {
                event_time_ns: Some(_)
            }
        )));
        assert_eq!(a.parse("PONG", &mut out).unwrap(), FrameKind::Control);
        let names: Vec<&str> = out
            .iter()
            .map(|e| match e {
                VenueEvent::Snapshot { .. } => "snapshot",
                VenueEvent::Delta { .. } => "delta",
                VenueEvent::Trade { .. } => "trade",
                VenueEvent::TopOfBook { .. } => "top",
                VenueEvent::Tick { .. } => "tick",
                VenueEvent::Closed { .. } => "closed",
                VenueEvent::Stats { .. } => "stats",
            })
            .collect();
        assert_eq!(
            names,
            ["snapshot", "delta", "trade", "top", "tick", "delta", "closed"]
        );
        let VenueEvent::Delta { frame, .. } = &out[1] else {
            panic!()
        };
        assert_eq!(frame.changes.len(), 2);
        assert_eq!(frame.changes[1].side, BookSide::Ask);
        assert_eq!(frame.timestamp_ns, 1_796_601_600_200_000_000);
        let VenueEvent::Trade { trade, .. } = &out[2] else {
            panic!()
        };
        assert_eq!(
            (trade.price, trade.size, trade.aggressor),
            (0.48, 12.5, TradeSide::Buy)
        );
        let SnapshotOutcome::BookWithTick { frame, tick } = parse_rest_book(REST_BOOK).unwrap()
        else {
            panic!()
        };
        assert_eq!(tick, TickRule::Fixed { tick: 0.01 });
        assert_eq!(frame.bids.len(), 3);
    }

    fn statuses(envs: &[MarketTickEnvelope], state: StreamState) -> usize {
        envs.iter()
            .filter(|e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == state))
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn pings_subscribes_and_resyncs_over_rest_after_disconnect_and_silence() {
        let t = ScriptedTransport::new();
        for _ in 0..3 {
            t.push(RawResponse::ok(REST_BOOK));
        }
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = supervisor(
            &[token(YES)],
            endpoints(),
            gateway(&t),
            publisher.clone(),
            Arc::new(connector),
            clock(),
        )
        .unwrap();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(sup.run_until(async move {
            let _ = stop_rx.await;
        }));

        let mut s1 = accept(&mut servers).await;
        let sub = s1.recv_text().await;
        assert_eq!(
            sub,
            format!(r#"{{"assets_ids":["{YES}"],"type":"market","custom_feature_enabled":true}}"#)
        );
        let lines: Vec<&str> = WS_FRAMES.lines().collect();
        s1.send(lines[1]).await; // price_change
        s1.send(lines[2]).await; // trade
                                 // The client pings every 10 s; PONG replies are not data.
        let t0 = tokio::time::Instant::now();
        assert_eq!(s1.recv_text().await, "PING");
        s1.send("PONG").await;
        assert_eq!(s1.recv_text().await, "PING");
        let elapsed = tokio::time::Instant::now() - t0;
        assert!(elapsed >= Duration::from_secs(10), "{elapsed:?}");
        s1.send(lines[1]).await;
        // Simulated disconnect: the server closes.
        drop(s1);
        let mut s2 = accept(&mut servers).await;
        let _ = s2.recv_text().await;
        // Silence > 30 s on the second session (PINGs answered, no data).
        for _ in 0..3 {
            assert_eq!(s2.recv_text().await, "PING");
            s2.send("PONG").await;
        }
        let mut s3 = accept(&mut servers).await;
        let _ = s3.recv_text().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        stop_tx.send(()).unwrap();
        task.await.unwrap().unwrap();
        drop((s2, s3));

        // One REST /book per session: initial, after the disconnect, after the silence.
        let reqs = t.requests();
        assert_eq!(reqs.len(), 3);
        for r in &reqs {
            assert_eq!(
                r.url.as_str(),
                format!("https://clob.loopback.test/book?token_id={YES}")
            );
        }
        let envs = publisher.envelopes();
        let snaps = envs
            .iter()
            .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
            .count();
        assert_eq!(snaps, 3);
        assert!(statuses(&envs, StreamState::Stale) >= 4);
        let stale_silent = envs.iter().any(|e| {
            matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Stale && s.silent_for_ms > 30_000)
        });
        assert!(stale_silent);
        assert!(envs
            .iter()
            .any(|e| matches!(e.payload, MarketTickPayload::Trade(_))
                && e.freshness == FreshnessBadge::Live));
        for e in &envs {
            if let MarketTickPayload::BookSnapshot(s) = &e.payload {
                assert!(s
                    .bids
                    .iter()
                    .chain(&s.asks)
                    .all(|l| (0.0..=1.0).contains(&l.price)));
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn book_404_closes_the_market_without_retry() {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 404,
            retry_after: None,
            body: b"{}".to_vec(),
        });
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = supervisor(
            &[token(YES)],
            endpoints(),
            gateway(&t),
            publisher.clone(),
            Arc::new(connector),
            clock(),
        )
        .unwrap();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        let _ = s.recv_text().await;
        // The unsubscribe frame follows the close.
        let unsub = s.recv_text().await;
        assert!(
            unsub.contains("unsubscribe") && unsub.contains(YES),
            "{unsub}"
        );
        // Every instrument is closed, so the supervisor ends on its own.
        tokio::time::timeout(Duration::from_secs(120), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(t.requests().len(), 1, "a resolved market is never retried");
        let envs = publisher.envelopes();
        let closed: Vec<_> = envs
            .iter()
            .filter(|e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Closed))
            .collect();
        assert_eq!(closed.len(), 2); // book + trade topics
        assert!(closed.iter().all(|e| e.freshness == FreshnessBadge::Stale));
    }

    #[tokio::test]
    async fn real_tcp_loopback_session_with_the_production_connector() {
        use futures_util::StreamExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            loop {
                if let Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) = ws.next().await
                {
                    return t.as_str().to_owned();
                }
            }
        });
        let mut ep = endpoints();
        ep.ws = format!("ws://127.0.0.1:{port}/ws/market");
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok(REST_BOOK));
        let publisher = CapturingPublisher::new();
        let sup = supervisor(
            &[token(YES)],
            ep,
            gateway(&t),
            publisher.clone(),
            Arc::new(TungsteniteConnector),
            clock(),
        )
        .unwrap();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let sub = tokio::time::timeout(Duration::from_secs(10), server)
            .await
            .unwrap()
            .unwrap();
        assert!(sub.contains(r#""custom_feature_enabled":true"#), "{sub}");
        task.abort();
    }
}
