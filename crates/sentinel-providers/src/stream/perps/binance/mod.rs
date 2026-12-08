//! Binance USD-M perpetuals connector (SPEC-0007 §4.4).
//!
//! | Stream                 | Published as                                         |
//! |------------------------|------------------------------------------------------|
//! | `<sym>@depth@100ms`    | `BookDelta` (Binance `U`/`u`/`pu` sync)              |
//! | `<sym>@aggTrade`       | `Trade`                                              |
//! | `<sym>@markPrice@1s`   | `PerpStats` (mark, index, funding, next funding time)|
//! | `!forceOrder@arr`      | `Trade { is_liquidation: true }`                     |
//!
//! Order-book sync: buffer events, `GET /fapi/v1/depth?limit=1000` (weight 20), drop
//! `u < lastUpdateId`, first applied event `U <= lastUpdateId + 1` and
//! `u >= lastUpdateId`, then `pu == previous u`; any break resyncs. Tick size comes
//! from `exchangeInfo` `PRICE_FILTER.tickSize`, the funding interval from `fundingInfo`
//! (8 h when absent), open interest from `openInterest` polled every 30 s. Sessions are
//! re-established proactively after 23 h 50 m (Binance caps them at 24 h).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::{
    BookSide, DataHubPublisher, DataHubTopic, InstrumentKey, PerpStatsUpdate, ProviderId,
    TradeSide, TradeTick, VenueInstrumentKey, VenueSymbol,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{BoxFuture, GatewayRequest, HttpGateway};
use crate::official::clock::Clock;
use crate::rate_limit::RateLimiter;
use crate::stream::book::{LevelChange, SizeUpdate};
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{
    funding, parse_decimal, LotMultiplier, TickRule, Units, BINANCE_DEFAULT_FUNDING_SECS,
};
use crate::stream::ws_supervisor::{
    now_ns, BookFrame, DeltaFrame, FrameKind, Heartbeat, InstrumentSpec, SeqRule, SnapshotOutcome,
    Supervisor, SupervisorConfig, VenueAdapter, VenueEvent, WsConnector, WsRequest,
};

/// Provider id.
pub const VENUE: &str = "binance";
/// Request weight per minute.
pub const WEIGHT_PER_MINUTE: u32 = 2_400;
/// Burst of the weight limiter (one second of budget).
pub const WEIGHT_BURST: u32 = 40;
/// Weight of `depth?limit=1000`.
pub const DEPTH_WEIGHT: u32 = 20;
/// Weight of `exchangeInfo`, `fundingInfo` and `openInterest`.
pub const LIGHT_WEIGHT: u32 = 1;
/// Depth snapshot size.
pub const DEPTH_LIMIT: &str = "1000";
/// Open-interest poll period per symbol.
pub const OPEN_INTEREST_EVERY: Duration = Duration::from_secs(30);
/// Proactive reconnect (sessions are capped at 24 h).
pub const MAX_SESSION: Duration = Duration::from_secs(23 * 3_600 + 50 * 60);

/// Base URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinanceEndpoints {
    /// Combined-stream WebSocket base.
    pub ws: String,
    /// REST base.
    pub rest: String,
}

impl BinanceEndpoints {
    /// Production endpoints.
    #[must_use]
    pub fn production() -> Self {
        Self {
            ws: "wss://fstream.binance.com/stream".into(),
            rest: "https://fapi.binance.com".into(),
        }
    }
}

/// Request-weight limiter (2,400 per minute).
pub fn weight_limiter() -> Result<RateLimiter, ProviderError> {
    RateLimiter::gcra_fixed_window(WEIGHT_PER_MINUTE, Duration::from_secs(60), WEIGHT_BURST)
}

fn ms_ns(ms: i64) -> i64 {
    ms.saturating_mul(1_000_000)
}

async fn get_text(
    gateway: &HttpGateway,
    endpoints: &BinanceEndpoints,
    path: &str,
    query: &[(&str, &str)],
    cost: u32,
) -> Result<String, StreamError> {
    let url = format!("{}{path}", endpoints.rest.trim_end_matches('/'));
    let mut req = GatewayRequest::new(VENUE, &url)?.with_cost(cost);
    for (k, v) in query {
        req = req.with_query(k, *v);
    }
    let resp = gateway.get(&req).await?;
    String::from_utf8(resp.body).map_err(|_| StreamError::protocol(VENUE, "body is not utf-8"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Filter<'a> {
    #[serde(borrow)]
    filter_type: &'a str,
    #[serde(default, borrow)]
    tick_size: Option<&'a str>,
}

#[derive(Deserialize)]
struct SymbolInfo<'a> {
    #[serde(borrow)]
    symbol: &'a str,
    #[serde(default, borrow)]
    filters: Vec<Filter<'a>>,
}

#[derive(Deserialize)]
struct ExchangeInfo<'a> {
    #[serde(borrow)]
    symbols: Vec<SymbolInfo<'a>>,
}

/// `symbol → PRICE_FILTER.tickSize` from an `exchangeInfo` body.
pub fn parse_tick_sizes(body: &str) -> Result<HashMap<String, f64>, StreamError> {
    let info: ExchangeInfo<'_> = sonic_rs::from_str(body)
        .map_err(|_| StreamError::protocol(VENUE, "malformed exchangeInfo"))?;
    let mut out = HashMap::new();
    for s in info.symbols {
        if let Some(t) = s
            .filters
            .iter()
            .find(|f| f.filter_type == "PRICE_FILTER")
            .and_then(|f| f.tick_size)
        {
            out.insert(s.symbol.to_owned(), parse_decimal(VENUE, t)?);
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FundingInfo<'a> {
    #[serde(borrow)]
    symbol: &'a str,
    #[serde(default)]
    funding_interval_hours: Option<u32>,
}

/// `symbol → funding interval (s)` from a `fundingInfo` body (absent symbols are 8 h).
pub fn parse_funding_intervals(body: &str) -> Result<HashMap<String, u32>, StreamError> {
    let rows: Vec<FundingInfo<'_>> = sonic_rs::from_str(body)
        .map_err(|_| StreamError::protocol(VENUE, "malformed fundingInfo"))?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            r.funding_interval_hours
                .filter(|h| *h > 0)
                .map(|h| (r.symbol.to_owned(), h.saturating_mul(3_600)))
        })
        .collect())
}

type Level<'a> = (&'a str, &'a str);

#[derive(Deserialize)]
struct RestDepth<'a> {
    #[serde(rename = "lastUpdateId")]
    last_update_id: u64,
    #[serde(rename = "T", default)]
    transaction_ms: Option<i64>,
    #[serde(rename = "E", default)]
    event_ms: Option<i64>,
    #[serde(borrow)]
    bids: Vec<Level<'a>>,
    #[serde(borrow)]
    asks: Vec<Level<'a>>,
}

fn levels(raw: &[Level<'_>]) -> Result<Vec<(f64, f64)>, StreamError> {
    raw.iter()
        .map(|(p, q)| Ok((parse_decimal(VENUE, p)?, parse_decimal(VENUE, q)?)))
        .collect()
}

/// Parses a `depth` body into a snapshot (`sequence = lastUpdateId`).
pub fn parse_depth(body: &str, fallback_ns: i64) -> Result<BookFrame, StreamError> {
    let d: RestDepth<'_> =
        sonic_rs::from_str(body).map_err(|_| StreamError::protocol(VENUE, "malformed depth"))?;
    Ok(BookFrame {
        timestamp_ns: d.transaction_ms.or(d.event_ms).map_or(fallback_ns, ms_ns),
        sequence: d.last_update_id,
        bids: levels(&d.bids)?,
        asks: levels(&d.asks)?,
    })
}

#[derive(Deserialize)]
struct Combined<'a> {
    #[serde(borrow)]
    stream: &'a str,
    #[serde(borrow)]
    data: sonic_rs::LazyValue<'a>,
}

#[derive(Deserialize)]
struct DepthUpdate<'a> {
    #[serde(rename = "E")]
    event_ms: i64,
    #[serde(rename = "T", default)]
    transaction_ms: Option<i64>,
    #[serde(borrow, rename = "s")]
    symbol: &'a str,
    #[serde(rename = "U")]
    first: u64,
    #[serde(rename = "u")]
    last: u64,
    #[serde(rename = "pu")]
    prev: u64,
    #[serde(borrow, rename = "b")]
    bids: Vec<Level<'a>>,
    #[serde(borrow, rename = "a")]
    asks: Vec<Level<'a>>,
}

#[derive(Deserialize)]
struct AggTrade<'a> {
    #[serde(borrow, rename = "s")]
    symbol: &'a str,
    #[serde(rename = "a")]
    id: u64,
    #[serde(borrow, rename = "p")]
    price: &'a str,
    #[serde(borrow, rename = "q")]
    qty: &'a str,
    #[serde(rename = "T")]
    trade_ms: i64,
    #[serde(rename = "m")]
    buyer_is_maker: bool,
}

#[derive(Deserialize)]
struct MarkPrice<'a> {
    #[serde(rename = "E")]
    event_ms: i64,
    #[serde(borrow, rename = "s")]
    symbol: &'a str,
    #[serde(borrow, rename = "p")]
    mark: &'a str,
    #[serde(borrow, rename = "i", default)]
    index: Option<&'a str>,
    #[serde(borrow, rename = "r", default)]
    rate: Option<&'a str>,
    #[serde(rename = "T", default)]
    next_funding_ms: Option<i64>,
}

#[derive(Deserialize)]
struct ForceOrderInner<'a> {
    #[serde(borrow, rename = "s")]
    symbol: &'a str,
    #[serde(borrow, rename = "S")]
    side: &'a str,
    #[serde(borrow, rename = "q")]
    qty: &'a str,
    #[serde(borrow, rename = "p")]
    price: &'a str,
    #[serde(borrow, rename = "ap", default)]
    avg_price: Option<&'a str>,
    #[serde(borrow, rename = "z", default)]
    filled: Option<&'a str>,
    #[serde(rename = "T")]
    trade_ms: i64,
}

#[derive(Deserialize)]
struct ForceOrder<'a> {
    #[serde(borrow, rename = "o")]
    order: ForceOrderInner<'a>,
}

#[derive(Deserialize)]
struct OpenInterest<'a> {
    #[serde(borrow, rename = "openInterest")]
    open_interest: &'a str,
    #[serde(default)]
    time: Option<i64>,
}

fn from_raw<'a, T: Deserialize<'a>>(raw: &'a str, what: &str) -> Result<T, StreamError> {
    sonic_rs::from_str(raw).map_err(|_| StreamError::protocol(VENUE, format!("malformed {what}")))
}

/// Per-symbol metadata gathered at subscribe time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymbolMeta {
    /// `PRICE_FILTER.tickSize`.
    pub tick: f64,
    /// Funding interval in seconds.
    pub funding_interval_secs: u32,
}

/// Binance USD-M adapter.
pub struct BinanceAdapter {
    provider: ProviderId,
    endpoints: BinanceEndpoints,
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    specs: Vec<InstrumentSpec>,
    symbols: Vec<String>,
    funding_secs: Vec<u32>,
    by_symbol: HashMap<String, usize>,
}

impl std::fmt::Debug for BinanceAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinanceAdapter")
            .field("symbols", &self.symbols)
            .finish_non_exhaustive()
    }
}

impl BinanceAdapter {
    /// Adapter from already known per-symbol metadata (Rule D1: symbols resolved once).
    pub fn new(
        symbols: &[(VenueSymbol, SymbolMeta)],
        endpoints: BinanceEndpoints,
        gateway: HttpGateway,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, StreamError> {
        let provider = ProviderId::new(VENUE)?;
        let mut specs = Vec::new();
        let mut names = Vec::new();
        let mut funding_secs = Vec::new();
        let mut by_symbol = HashMap::new();
        for (symbol, meta) in symbols {
            if by_symbol.contains_key(symbol.as_str()) {
                continue;
            }
            let tick = TickRule::Fixed { tick: meta.tick };
            tick.validate(VENUE)?;
            let key = VenueInstrumentKey::new(provider.clone(), symbol.clone());
            by_symbol.insert(symbol.as_str().to_owned(), specs.len());
            names.push(symbol.as_str().to_owned());
            funding_secs.push(meta.funding_interval_secs);
            specs.push(InstrumentSpec {
                key: InstrumentKey::Venue(key.clone()),
                topics: [
                    Some(DataHubTopic::PerpBook(key.clone())),
                    Some(DataHubTopic::PerpTrade(key.clone())),
                    Some(DataHubTopic::PerpStats(key)),
                ],
                units: Units::new(LotMultiplier::from_symbol(VENUE, symbol.as_str())),
                tick,
            });
        }
        Ok(Self {
            provider,
            endpoints,
            gateway,
            clock,
            specs,
            symbols: names,
            funding_secs,
            by_symbol,
        })
    }

    /// Fetches `exchangeInfo` and `fundingInfo` (weight 1 each), then builds the adapter.
    pub async fn bootstrap(
        symbols: &[VenueSymbol],
        endpoints: BinanceEndpoints,
        gateway: HttpGateway,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, StreamError> {
        let ticks = parse_tick_sizes(
            &get_text(
                &gateway,
                &endpoints,
                "/fapi/v1/exchangeInfo",
                &[],
                LIGHT_WEIGHT,
            )
            .await?,
        )?;
        let intervals = parse_funding_intervals(
            &get_text(
                &gateway,
                &endpoints,
                "/fapi/v1/fundingInfo",
                &[],
                LIGHT_WEIGHT,
            )
            .await?,
        )?;
        let mut metas = Vec::new();
        for s in symbols {
            let tick = *ticks
                .get(s.as_str())
                .ok_or_else(|| ProviderError::Unresolved {
                    provider: VENUE,
                    symbol: s.as_str().to_owned(),
                })?;
            let funding_interval_secs = intervals
                .get(s.as_str())
                .copied()
                .unwrap_or(BINANCE_DEFAULT_FUNDING_SECS);
            metas.push((
                s.clone(),
                SymbolMeta {
                    tick,
                    funding_interval_secs,
                },
            ));
        }
        Self::new(&metas, endpoints, gateway, clock)
    }

    /// Combined-stream URL for every symbol (lower-case stream names).
    #[must_use]
    pub fn stream_url(&self) -> String {
        let mut streams: Vec<String> = Vec::new();
        for s in &self.symbols {
            let l = s.to_ascii_lowercase();
            streams.push(format!("{l}@depth@100ms"));
            streams.push(format!("{l}@aggTrade"));
            streams.push(format!("{l}@markPrice@1s"));
        }
        streams.push("!forceOrder@arr".into());
        format!("{}?streams={}", self.endpoints.ws, streams.join("/"))
    }

    fn idx(&self, symbol: &str) -> Option<usize> {
        self.by_symbol.get(symbol).copied()
    }

    fn change(side: BookSide, (p, q): &Level<'_>) -> Result<LevelChange, StreamError> {
        Ok(LevelChange {
            side,
            price: parse_decimal(VENUE, p)?,
            size: SizeUpdate::Absolute(parse_decimal(VENUE, q)?),
        })
    }
}

impl VenueAdapter for BinanceAdapter {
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
        WsRequest::new(&self.stream_url())
    }

    fn subscribe_frames(&self, _active: &[bool]) -> Vec<String> {
        Vec::new() // streams are named in the combined-stream URL
    }

    fn heartbeat(&self) -> Heartbeat {
        Heartbeat::ServerPing
    }

    fn max_session(&self) -> Option<Duration> {
        Some(MAX_SESSION)
    }

    fn seq_rule(&self) -> SeqRule {
        SeqRule::Binance
    }

    fn rest_resync(&self) -> bool {
        true
    }

    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError> {
        let combined: Combined<'_> = from_raw(text, "combined frame")?;
        let raw = combined.data.as_raw_str();
        let stream = combined.stream;
        if stream.ends_with("@depth@100ms") || stream.ends_with("@depth") {
            let d: DepthUpdate<'_> = from_raw(raw, "depthUpdate")?;
            let ts = ms_ns(d.transaction_ms.unwrap_or(d.event_ms));
            if let Some(idx) = self.idx(d.symbol) {
                let mut changes = Vec::with_capacity(d.bids.len() + d.asks.len());
                for l in &d.bids {
                    changes.push(Self::change(BookSide::Bid, l)?);
                }
                for l in &d.asks {
                    changes.push(Self::change(BookSide::Ask, l)?);
                }
                out.push(VenueEvent::Delta {
                    idx,
                    frame: DeltaFrame {
                        timestamp_ns: ts,
                        first_seq: d.first,
                        last_seq: d.last,
                        prev_seq: Some(d.prev),
                        changes,
                    },
                });
            }
            Ok(FrameKind::Data {
                event_time_ns: Some(ts),
            })
        } else if stream.ends_with("@aggTrade") {
            let t: AggTrade<'_> = from_raw(raw, "aggTrade")?;
            let ts = ms_ns(t.trade_ms);
            if let Some(idx) = self.idx(t.symbol) {
                let units = self.specs[idx].units;
                out.push(VenueEvent::Trade {
                    idx,
                    trade: TradeTick {
                        instrument: self.specs[idx].key.clone(),
                        timestamp_ns: ts,
                        price: units.price(parse_decimal(VENUE, t.price)?),
                        size: units.size(parse_decimal(VENUE, t.qty)?),
                        // Buyer is maker => the seller was the aggressor.
                        aggressor: if t.buyer_is_maker {
                            TradeSide::Sell
                        } else {
                            TradeSide::Buy
                        },
                        is_liquidation: false,
                        trade_id: Some(t.id.to_string()),
                    },
                });
            }
            Ok(FrameKind::Data {
                event_time_ns: Some(ts),
            })
        } else if stream.contains("@markPrice") {
            let m: MarkPrice<'_> = from_raw(raw, "markPriceUpdate")?;
            let ts = ms_ns(m.event_ms);
            if let Some(idx) = self.idx(m.symbol) {
                let units = self.specs[idx].units;
                let funding = match m.rate.filter(|r| !r.is_empty()) {
                    Some(r) => Some(funding(
                        parse_decimal(VENUE, r)?,
                        self.funding_secs[idx],
                        m.next_funding_ms.filter(|t| *t > 0).map(ms_ns),
                    )?),
                    None => None,
                };
                let index = m
                    .index
                    .filter(|i| !i.is_empty())
                    .map(|i| parse_decimal(VENUE, i).map(|v| units.price(v)))
                    .transpose()?;
                out.push(VenueEvent::Stats {
                    idx,
                    stats: PerpStatsUpdate {
                        instrument: VenueInstrumentKey::new(
                            self.provider.clone(),
                            VenueSymbol::new(m.symbol)?,
                        ),
                        timestamp_ns: ts,
                        mark_price: Some(units.price(parse_decimal(VENUE, m.mark)?)),
                        index_price: index,
                        open_interest_base: None,
                        funding,
                    },
                });
            }
            Ok(FrameKind::Data {
                event_time_ns: Some(ts),
            })
        } else if stream.ends_with("forceOrder@arr") || stream.ends_with("@forceOrder") {
            let f: ForceOrder<'_> = from_raw(raw, "forceOrder")?;
            let o = f.order;
            let ts = ms_ns(o.trade_ms);
            if let Some(idx) = self.idx(o.symbol) {
                let units = self.specs[idx].units;
                let price = o
                    .avg_price
                    .filter(|p| !p.is_empty() && *p != "0")
                    .unwrap_or(o.price);
                let qty = o
                    .filled
                    .filter(|q| !q.is_empty() && *q != "0")
                    .unwrap_or(o.qty);
                out.push(VenueEvent::Trade {
                    idx,
                    trade: TradeTick {
                        instrument: self.specs[idx].key.clone(),
                        timestamp_ns: ts,
                        price: units.price(parse_decimal(VENUE, price)?),
                        size: units.size(parse_decimal(VENUE, qty)?),
                        aggressor: match o.side {
                            "BUY" => TradeSide::Buy,
                            "SELL" => TradeSide::Sell,
                            _ => TradeSide::Unknown,
                        },
                        is_liquidation: true,
                        trade_id: None,
                    },
                });
            }
            Ok(FrameKind::Data {
                event_time_ns: Some(ts),
            })
        } else {
            Ok(FrameKind::Control)
        }
    }

    fn fetch_snapshot(
        &self,
        idx: usize,
    ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
        let symbol = self.symbols.get(idx)?.clone();
        let gateway = self.gateway.clone();
        let endpoints = self.endpoints.clone();
        let clock = Arc::clone(&self.clock);
        Some(Box::pin(async move {
            let body = get_text(
                &gateway,
                &endpoints,
                "/fapi/v1/depth",
                &[("symbol", symbol.as_str()), ("limit", DEPTH_LIMIT)],
                DEPTH_WEIGHT,
            )
            .await?;
            parse_depth(&body, now_ns(clock.as_ref())).map(SnapshotOutcome::Book)
        }))
    }

    fn poll_every(&self) -> Option<Duration> {
        Some(OPEN_INTEREST_EVERY)
    }

    /// Open interest of every symbol (weight 1 each), as `PerpStats` with only OI set.
    fn poll(&self) -> Option<BoxFuture<'static, Result<Vec<VenueEvent>, StreamError>>> {
        let symbols = self.symbols.clone();
        let units: Vec<Units> = self.specs.iter().map(|s| s.units).collect();
        let provider = self.provider.clone();
        let gateway = self.gateway.clone();
        let endpoints = self.endpoints.clone();
        let clock = Arc::clone(&self.clock);
        Some(Box::pin(async move {
            let mut events = Vec::with_capacity(symbols.len());
            for (idx, symbol) in symbols.iter().enumerate() {
                let body = get_text(
                    &gateway,
                    &endpoints,
                    "/fapi/v1/openInterest",
                    &[("symbol", symbol.as_str())],
                    LIGHT_WEIGHT,
                )
                .await?;
                let oi: OpenInterest<'_> = from_raw(&body, "openInterest")?;
                events.push(VenueEvent::Stats {
                    idx,
                    stats: PerpStatsUpdate {
                        instrument: VenueInstrumentKey::new(
                            provider.clone(),
                            VenueSymbol::new(symbol.as_str())?,
                        ),
                        timestamp_ns: oi.time.map_or_else(|| now_ns(clock.as_ref()), ms_ns),
                        mark_price: None,
                        index_price: None,
                        open_interest_base: Some(
                            units[idx].size(parse_decimal(VENUE, oi.open_interest)?),
                        ),
                        funding: None,
                    },
                });
            }
            Ok(events)
        }))
    }
}

/// Bootstraps metadata and builds the Binance supervisor.
pub async fn supervisor<P: DataHubPublisher + Send + Sync>(
    symbols: &[VenueSymbol],
    endpoints: BinanceEndpoints,
    gateway: HttpGateway,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    clock: Arc<dyn Clock>,
) -> Result<Supervisor<BinanceAdapter, P>, StreamError> {
    let adapter =
        BinanceAdapter::bootstrap(symbols, endpoints, gateway, Arc::clone(&clock)).await?;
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
    use sentinel_core::{FreshnessBadge, MarketTickPayload, StreamState};

    use super::*;
    use std::sync::Mutex;

    use crate::http::{GatewayRequest, HttpTransport, RawResponse, ScriptedTransport};
    use crate::official::clock::FixedClock;
    use crate::stream::test_support::CapturingPublisher;
    use crate::stream::ws_supervisor::testing::{accept, duplex_connector};
    use crate::stream::ws_supervisor::SupervisorStats;

    const EXCHANGE_INFO: &str = include_str!("../../fixtures/binance/exchange_info.json");
    const FUNDING_INFO: &str = include_str!("../../fixtures/binance/funding_info.json");
    const DEPTH: &str = include_str!("../../fixtures/binance/depth_btcusdt.json");
    const OPEN_INTEREST: &str = include_str!("../../fixtures/binance/open_interest.json");
    const FRAMES: &str = include_str!("../../fixtures/binance/ws_frames.jsonl");

    /// Answers by path, so the open-interest poll cannot steal a depth response.
    #[derive(Default)]
    struct Routed {
        urls: Mutex<Vec<String>>,
    }

    impl HttpTransport for Routed {
        fn execute<'a>(
            &'a self,
            req: &'a GatewayRequest,
        ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
            let url = req.resolved_url().to_string();
            self.urls.lock().unwrap().push(url.clone());
            let body = if url.contains("/exchangeInfo") {
                EXCHANGE_INFO
            } else if url.contains("/fundingInfo") {
                FUNDING_INFO
            } else if url.contains("/openInterest") {
                OPEN_INTEREST
            } else if url.contains("symbol=1000PEPEUSDT") {
                PEPE_DEPTH
            } else {
                DEPTH
            };
            Box::pin(async move { Ok(RawResponse::ok(body)) })
        }
    }

    // Every 1000PEPE level is on its 1e-7 grid.
    const PEPE_DEPTH: &str = r#"{"lastUpdateId":5,"T":1796601600000,"bids":[["0.0123450","100"]],"asks":[["0.0123460","50"]]}"#;

    fn endpoints() -> BinanceEndpoints {
        BinanceEndpoints {
            ws: "ws://fstream.loopback.test/stream".into(),
            rest: "https://fapi.loopback.test".into(),
        }
    }

    fn clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock("2026-12-07T00:00:02Z".parse().unwrap()))
    }

    fn sym(s: &str) -> VenueSymbol {
        VenueSymbol::new(s).unwrap()
    }

    #[test]
    fn metadata_parsing_reads_tick_size_and_funding_interval() {
        let ticks = parse_tick_sizes(EXCHANGE_INFO).unwrap();
        assert_eq!(ticks["BTCUSDT"], 0.10);
        assert_eq!(ticks["1000PEPEUSDT"], 0.000_000_1);
        let intervals = parse_funding_intervals(FUNDING_INFO).unwrap();
        assert_eq!(intervals["1000PEPEUSDT"], 4 * 3_600);
        assert!(!intervals.contains_key("BTCUSDT"));
        assert_eq!(
            TickRule::Fixed {
                tick: ticks["BTCUSDT"]
            }
            .tick_at(78_000.0),
            0.10
        );
    }

    #[tokio::test(start_paused = true)]
    async fn depth_sync_rejects_a_pu_break_and_resyncs_and_normalizes_units() {
        let t = Arc::new(Routed::default());
        let gw = HttpGateway::with_transport(t.clone(), weight_limiter().unwrap());
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = supervisor(
            &[sym("BTCUSDT"), sym("1000PEPEUSDT")],
            endpoints(),
            gw,
            publisher.clone(),
            Arc::new(connector.clone()),
            clock(),
        )
        .await
        .unwrap();
        let stats = sup.stats();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        let lines: Vec<&str> = FRAMES.lines().collect();
        for line in &lines {
            s.send(line).await;
        }
        tokio::time::sleep(Duration::from_secs(31)).await;
        task.abort();

        let url = connector.connects.lock().unwrap()[0].1.clone();
        // Logged without the stream list (query stripped).
        assert!(
            url.contains("url: \"ws://fstream.loopback.test/stream\""),
            "{url}"
        );
        assert!(!url.contains("streams="), "{url}");
        let reqs: Vec<String> = t.urls.lock().unwrap().clone();
        assert_eq!(reqs[0], "https://fapi.loopback.test/fapi/v1/exchangeInfo");
        assert_eq!(reqs[1], "https://fapi.loopback.test/fapi/v1/fundingInfo");
        let depth_calls = reqs.iter().filter(|u| u.contains("/fapi/v1/depth")).count();
        assert_eq!(depth_calls, 3, "{reqs:?}");
        assert!(reqs
            .iter()
            .any(|u| u.ends_with("/fapi/v1/depth?symbol=BTCUSDT&limit=1000")));
        assert!(reqs
            .iter()
            .any(|u| u.contains("/fapi/v1/openInterest?symbol=BTCUSDT")));
        assert_eq!(SupervisorStats::get(&stats.sequence_gaps), 1);

        let envs = publisher.envelopes();
        let btc: VenueInstrumentKey = "binance:BTCUSDT".parse().unwrap();
        let book: Vec<String> = envs
            .iter()
            .filter(|e| e.topic == DataHubTopic::PerpBook(btc.clone()))
            .filter(|e| !matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Live))
            .map(|e| match &e.payload {
                MarketTickPayload::BookSnapshot(s) => format!("snap@{}", s.sequence),
                MarketTickPayload::BookDelta(d) => format!("delta@{}", d.sequence),
                MarketTickPayload::Status(s) => format!("{:?}", s.state),
                _ => "other".into(),
            })
            .collect();
        // u=999 < 1000 dropped; 1000..1004 is the first applied (U <= L+1 <= u);
        // 1005..1009 chains on pu; 1012..1015 breaks pu (1011 != 1009) and resyncs.
        // One delta per changed level; 30 s of silence then marks the book stale.
        assert_eq!(
            book,
            [
                "Resyncing",
                "snap@1000",
                "delta@1004",
                "delta@1004",
                "delta@1009",
                "Resyncing",
                "snap@1000",
                "Stale"
            ]
        );
        let trades: Vec<&TradeTick> = envs
            .iter()
            .filter_map(|e| match &e.payload {
                MarketTickPayload::Trade(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(trades.len(), 3);
        assert_eq!(trades[0].aggressor, TradeSide::Sell);
        assert_eq!(trades[0].trade_id.as_deref(), Some("5933014"));
        assert!(trades[1].is_liquidation && trades[1].price == 77_995.5);
        // 1000PEPEUSDT: per-coin price and base-unit size.
        assert_eq!(trades[2].price, 0.012_345_6 / 1_000.0);
        assert_eq!(trades[2].size, 250_000.0);
        let stats: Vec<&PerpStatsUpdate> = envs
            .iter()
            .filter_map(|e| match &e.payload {
                MarketTickPayload::PerpStats(s) => Some(s),
                _ => None,
            })
            .collect();
        let btc_mark = stats
            .iter()
            .find(|s| s.mark_price.is_some() && s.instrument == btc)
            .unwrap();
        let f = btc_mark.funding.unwrap();
        assert_eq!(
            (f.raw_rate, f.interval_secs, f.rate_8h),
            (0.0001, 28_800, 0.0001)
        );
        assert_eq!(f.next_funding_ns, Some(1_796_630_400_000_000_000));
        let pepe_mark = stats
            .iter()
            .find(|s| s.mark_price.is_some() && s.instrument.symbol.as_str() == "1000PEPEUSDT")
            .unwrap();
        let pf = pepe_mark.funding.unwrap();
        assert_eq!((pf.interval_secs, pf.rate_8h), (14_400, 0.0001));
        assert_eq!(pepe_mark.mark_price, Some(0.012_34 / 1_000.0));
        let oi = |sym: &str| {
            stats
                .iter()
                .find(|s| s.open_interest_base.is_some() && s.instrument.symbol.as_str() == sym)
                .and_then(|s| s.open_interest_base)
        };
        assert_eq!(oi("BTCUSDT"), Some(10_659.509));
        // Contracts of 1,000 PEPE → base units.
        assert_eq!(oi("1000PEPEUSDT"), Some(10_659_509.0));
        // 1000PEPE book levels are published per coin.
        let pepe: VenueInstrumentKey = "binance:1000PEPEUSDT".parse().unwrap();
        let pepe_snap = envs
            .iter()
            .find_map(|e| match &e.payload {
                MarketTickPayload::BookSnapshot(s)
                    if e.topic == DataHubTopic::PerpBook(pepe.clone()) =>
                {
                    Some(s)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(pepe_snap.bids[0].price, 0.012_345 / 1_000.0);
        assert_eq!(pepe_snap.bids[0].size, 100_000.0);
        assert!(envs
            .iter()
            .filter(|e| !matches!(e.payload, MarketTickPayload::Status(_)))
            .all(|e| e.freshness == FreshnessBadge::Live));
    }

    #[test]
    fn session_cap_and_heartbeat_follow_the_venue() {
        let a = BinanceAdapter::new(
            &[(
                sym("BTCUSDT"),
                SymbolMeta {
                    tick: 0.1,
                    funding_interval_secs: BINANCE_DEFAULT_FUNDING_SECS,
                },
            )],
            BinanceEndpoints::production(),
            HttpGateway::with_transport(
                Arc::new(ScriptedTransport::new()),
                weight_limiter().unwrap(),
            ),
            clock(),
        )
        .unwrap();
        assert_eq!(a.max_session(), Some(Duration::from_secs(85_800)));
        assert_eq!(a.heartbeat(), Heartbeat::ServerPing);
        assert_eq!(
            a.stream_url(),
            "wss://fstream.binance.com/stream?streams=btcusdt@depth@100ms/btcusdt@aggTrade/btcusdt@markPrice@1s/!forceOrder@arr"
        );
    }
}
