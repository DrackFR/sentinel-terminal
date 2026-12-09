//! Kalshi connector (SPEC-0007 §4.3): signed WebSocket handshake (Ed25519 default,
//! RSA-PSS) and keyless public REST orderbook reads. Read-only: no write bucket and no
//! signed REST call.
//!
//! The book is the YES contract: bids are YES bids, asks are `1 - NO bid`. Cent prices
//! map to probabilities with `/ 100`. `orderbook_delta` carries `seq`; the REST
//! orderbook is the resync snapshot, and a WebSocket `orderbook_snapshot` is accepted as
//! the base for later deltas when its `seq` is not older. Because only a WebSocket
//! snapshot re-bases the sequence, a gap re-establishes the subscription.

pub mod signing;

use std::collections::HashMap;
use std::sync::Arc;

use sentinel_core::{
    BookSide, DataHubPublisher, DataHubTopic, InstrumentKey, ProviderId, TradeSide, TradeTick,
    VenueInstrumentKey, VenueSymbol,
};
use serde::Deserialize;

pub use signing::{KalshiCredentials, KalshiKeyAlgorithm, SignedHeaders};

use crate::error::ProviderError;
use crate::http::{BoxFuture, GatewayRequest, HttpGateway};
use crate::official::clock::Clock;
use crate::rate_limit::RateLimiter;
use crate::stream::book::{LevelChange, SizeUpdate};
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{TickRule, Units};
use crate::stream::ws_supervisor::{
    now_ns, BookFrame, DeltaFrame, FrameKind, Heartbeat, InstrumentSpec, SeqRule, SnapshotOutcome,
    Supervisor, SupervisorConfig, VenueAdapter, VenueEvent, WsConnector, WsRequest,
};

/// Provider id.
pub const VENUE: &str = "kalshi";
/// Read tokens per second (Basic tier) and bucket capacity.
pub const READ_TOKENS_PER_SEC: u32 = 200;
/// Token cost of one orderbook GET.
pub const ORDERBOOK_COST: u32 = 10;
/// One cent, the YES-book tick.
pub const CENT_TICK: f64 = 0.01;

/// Base URLs (constants verified against the vendor docs; tests use loopback URLs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KalshiEndpoints {
    /// REST base (`.../trade-api/v2`).
    pub rest: String,
    /// WebSocket URL (`.../trade-api/ws/v2`).
    pub ws: String,
}

impl KalshiEndpoints {
    /// Production endpoints.
    #[must_use]
    pub fn production() -> Self {
        Self {
            rest: "https://external-api.kalshi.com/trade-api/v2".into(),
            ws: "wss://external-api-ws.kalshi.com/trade-api/ws/v2".into(),
        }
    }
}

/// Read limiter: `token_bucket(200, 200.0)`.
pub fn read_limiter() -> Result<RateLimiter, ProviderError> {
    RateLimiter::token_bucket(READ_TOKENS_PER_SEC, f64::from(READ_TOKENS_PER_SEC))
}

/// A cent price as a probability. Venue input outside `0..=100` is a protocol error
/// (never an overflow, never a probability outside `[0, 1]`).
fn cents(c: i64) -> Result<f64, StreamError> {
    if !(0..=100).contains(&c) {
        return Err(StreamError::protocol(VENUE, "cent price out of range"));
    }
    // Cent prices are 0..=100: exact as f64.
    #[allow(clippy::cast_precision_loss)]
    let c = c as f64;
    Ok(c / 100.0)
}

fn no_to_yes_ask(no_cents: i64) -> Result<f64, StreamError> {
    // Range-checked first, so `100 - no_cents` cannot overflow.
    cents(no_cents)?;
    cents(100 - no_cents)
}

/// The keyless orderbook request (`GatewayRequest::with_cost(10)`).
pub fn orderbook_request(
    endpoints: &KalshiEndpoints,
    ticker: &str,
) -> Result<GatewayRequest, StreamError> {
    let url = format!(
        "{}/markets/{ticker}/orderbook",
        endpoints.rest.trim_end_matches('/')
    );
    Ok(GatewayRequest::new(VENUE, &url)?.with_cost(ORDERBOOK_COST))
}

#[derive(Deserialize)]
struct RestBook {
    #[serde(default)]
    yes: Option<Vec<(i64, f64)>>,
    #[serde(default)]
    no: Option<Vec<(i64, f64)>>,
}

#[derive(Deserialize)]
struct RestBody {
    orderbook: RestBook,
}

/// `(price, size)` levels.
type Levels = Vec<(f64, f64)>;

fn yes_book(
    yes: Option<Vec<(i64, f64)>>,
    no: Option<Vec<(i64, f64)>>,
) -> Result<(Levels, Levels), StreamError> {
    Ok((
        yes.unwrap_or_default()
            .into_iter()
            .map(|(c, q)| Ok((cents(c)?, q)))
            .collect::<Result<_, StreamError>>()?,
        no.unwrap_or_default()
            .into_iter()
            .map(|(c, q)| Ok((no_to_yes_ask(c)?, q)))
            .collect::<Result<_, StreamError>>()?,
    ))
}

/// Parses a REST orderbook body (no sequence: `0`).
pub fn parse_rest_orderbook(body: &str, timestamp_ns: i64) -> Result<BookFrame, StreamError> {
    let parsed: RestBody = sonic_rs::from_str(body)
        .map_err(|_| StreamError::protocol(VENUE, "malformed orderbook"))?;
    let (bids, asks) = yes_book(parsed.orderbook.yes, parsed.orderbook.no)?;
    Ok(BookFrame {
        timestamp_ns,
        sequence: 0,
        bids,
        asks,
    })
}

/// Fetches the REST orderbook snapshot. HTTP 429 without `Retry-After` goes through the
/// gateway's `on_throttled(None)` ladder (50 ms, jittered); nothing is re-implemented.
pub async fn fetch_orderbook(
    gateway: &HttpGateway,
    endpoints: &KalshiEndpoints,
    ticker: &str,
    timestamp_ns: i64,
) -> Result<BookFrame, StreamError> {
    let resp = gateway.get(&orderbook_request(endpoints, ticker)?).await?;
    let text = std::str::from_utf8(&resp.body)
        .map_err(|_| StreamError::protocol(VENUE, "orderbook body is not utf-8"))?;
    parse_rest_orderbook(text, timestamp_ns)
}

#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum KalshiTs<'a> {
    Secs(i64),
    #[serde(borrow)]
    Text(&'a str),
}

fn ts_ns(ts: Option<KalshiTs<'_>>) -> Option<i64> {
    match ts? {
        KalshiTs::Secs(s) => s.checked_mul(1_000_000_000),
        KalshiTs::Text(t) => t
            .parse::<jiff::Timestamp>()
            .ok()
            .and_then(|t| i64::try_from(t.as_nanosecond()).ok()),
    }
}

#[derive(Deserialize)]
struct Msg<'a> {
    #[serde(default, borrow)]
    market_ticker: Option<&'a str>,
    #[serde(default)]
    yes: Option<Vec<(i64, f64)>>,
    #[serde(default)]
    no: Option<Vec<(i64, f64)>>,
    #[serde(default)]
    price: Option<i64>,
    #[serde(default)]
    delta: Option<f64>,
    #[serde(default, borrow)]
    side: Option<&'a str>,
    #[serde(default, borrow)]
    ts: Option<KalshiTs<'a>>,
    #[serde(default, borrow)]
    trade_id: Option<&'a str>,
    #[serde(default)]
    yes_price: Option<i64>,
    #[serde(default)]
    count: Option<f64>,
    #[serde(default, borrow)]
    taker_side: Option<&'a str>,
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow, rename = "type")]
    kind: &'a str,
    #[serde(default)]
    seq: Option<u64>,
    #[serde(default, borrow)]
    msg: Option<Msg<'a>>,
}

/// Kalshi WebSocket adapter (`orderbook_delta` + `trade`).
pub struct KalshiAdapter {
    provider: ProviderId,
    endpoints: KalshiEndpoints,
    credentials: KalshiCredentials,
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    specs: Vec<InstrumentSpec>,
    tickers: Vec<String>,
    by_ticker: HashMap<String, usize>,
}

impl std::fmt::Debug for KalshiAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KalshiAdapter")
            .field("tickers", &self.tickers)
            .field("credentials", &self.credentials)
            .finish_non_exhaustive()
    }
}

impl KalshiAdapter {
    /// Adapter for market tickers, resolved once into `prediction:*` topics (Rule D1).
    pub fn new(
        tickers: &[VenueSymbol],
        endpoints: KalshiEndpoints,
        credentials: KalshiCredentials,
        gateway: HttpGateway,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, StreamError> {
        let provider = ProviderId::new(VENUE)?;
        let mut specs = Vec::new();
        let mut names = Vec::new();
        let mut by_ticker = HashMap::new();
        for t in tickers {
            if by_ticker.contains_key(t.as_str()) {
                continue;
            }
            let key = VenueInstrumentKey::new(provider.clone(), t.clone());
            by_ticker.insert(t.as_str().to_owned(), specs.len());
            names.push(t.as_str().to_owned());
            specs.push(InstrumentSpec {
                key: InstrumentKey::Venue(key.clone()),
                topics: [
                    Some(DataHubTopic::PredictionBook(key.clone())),
                    Some(DataHubTopic::PredictionTrade(key)),
                    None,
                ],
                units: Units::identity(),
                tick: TickRule::Fixed { tick: CENT_TICK },
            });
        }
        Ok(Self {
            provider,
            endpoints,
            credentials,
            gateway,
            clock,
            specs,
            tickers: names,
            by_ticker,
        })
    }

    fn idx(&self, msg: &Msg<'_>) -> Option<usize> {
        msg.market_ticker
            .and_then(|t| self.by_ticker.get(t).copied())
    }
}

impl VenueAdapter for KalshiAdapter {
    fn venue(&self) -> &'static str {
        VENUE
    }

    fn provider(&self) -> &ProviderId {
        &self.provider
    }

    fn instruments(&self) -> &[InstrumentSpec] {
        &self.specs
    }

    /// Signed with a fresh timestamp on every connect.
    fn request(&self) -> Result<WsRequest, StreamError> {
        let ts_ms = now_ns(self.clock.as_ref()) / 1_000_000;
        let headers = signing::sign_handshake(&self.credentials, ts_ms)?;
        WsRequest::new(&self.endpoints.ws)?
            .with_header(signing::HEADER_KEY, headers.key_id.expose())?
            .with_header(signing::HEADER_TIMESTAMP, &headers.timestamp_ms)?
            .with_header(signing::HEADER_SIGNATURE, headers.signature.expose())
    }

    fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
        let live: Vec<&str> = self
            .tickers
            .iter()
            .zip(active)
            .filter(|(_, a)| **a)
            .map(|(t, _)| t.as_str())
            .collect();
        // One orderbook subscription per ticker keeps `seq` per instrument.
        let mut frames: Vec<String> = live
            .iter()
            .enumerate()
            .map(|(i, t)| {
                format!(
                    r#"{{"id":{},"cmd":"subscribe","params":{{"channels":["orderbook_delta"],"market_ticker":"{t}"}}}}"#,
                    i + 1
                )
            })
            .collect();
        if !live.is_empty() {
            let list = sonic_rs::to_string(&live).unwrap_or_else(|_| "[]".into());
            frames.push(format!(
                r#"{{"id":{},"cmd":"subscribe","params":{{"channels":["trade"],"market_tickers":{list}}}}}"#,
                live.len() + 1
            ));
        }
        frames
    }

    fn heartbeat(&self) -> Heartbeat {
        Heartbeat::ServerPing
    }

    fn seq_rule(&self) -> SeqRule {
        SeqRule::Contiguous
    }

    fn rest_resync(&self) -> bool {
        true
    }

    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError> {
        let env: Envelope<'_> = sonic_rs::from_str(text)
            .map_err(|_| StreamError::protocol(VENUE, "malformed message"))?;
        let Some(msg) = env.msg else {
            return Ok(FrameKind::Control);
        };
        match env.kind {
            "orderbook_snapshot" => {
                let seq = env
                    .seq
                    .ok_or_else(|| StreamError::protocol(VENUE, "snapshot without seq"))?;
                let ts = ts_ns(msg.ts).unwrap_or_else(|| now_ns(self.clock.as_ref()));
                if let Some(idx) = self.idx(&msg) {
                    let (bids, asks) = yes_book(msg.yes, msg.no)?;
                    out.push(VenueEvent::Snapshot {
                        idx,
                        frame: BookFrame {
                            timestamp_ns: ts,
                            sequence: seq,
                            bids,
                            asks,
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: Some(ts),
                })
            }
            "orderbook_delta" => {
                let seq = env
                    .seq
                    .ok_or_else(|| StreamError::protocol(VENUE, "delta without seq"))?;
                let (Some(price), Some(delta), Some(side)) = (msg.price, msg.delta, msg.side)
                else {
                    return Err(StreamError::protocol(VENUE, "incomplete delta"));
                };
                let (side, price) = match side {
                    "yes" => (BookSide::Bid, cents(price)?),
                    "no" => (BookSide::Ask, no_to_yes_ask(price)?),
                    _ => return Err(StreamError::protocol(VENUE, "unknown delta side")),
                };
                let event_ts = ts_ns(msg.ts);
                let ts = event_ts.unwrap_or_else(|| now_ns(self.clock.as_ref()));
                if let Some(idx) = self.idx(&msg) {
                    out.push(VenueEvent::Delta {
                        idx,
                        frame: DeltaFrame {
                            timestamp_ns: ts,
                            first_seq: seq,
                            last_seq: seq,
                            prev_seq: None,
                            changes: vec![LevelChange {
                                side,
                                price,
                                size: SizeUpdate::Increment(delta),
                            }],
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: event_ts,
                })
            }
            "trade" => {
                let (Some(price), Some(count)) = (msg.yes_price, msg.count) else {
                    return Err(StreamError::protocol(VENUE, "incomplete trade"));
                };
                let event_ts = ts_ns(msg.ts);
                if let Some(idx) = self.idx(&msg) {
                    let price = cents(price)?;
                    let aggressor = match msg.taker_side {
                        Some("yes") => TradeSide::Buy,
                        Some("no") => TradeSide::Sell,
                        _ => TradeSide::Unknown,
                    };
                    out.push(VenueEvent::Trade {
                        idx,
                        trade: TradeTick {
                            instrument: self.specs[idx].key.clone(),
                            timestamp_ns: event_ts.unwrap_or_else(|| now_ns(self.clock.as_ref())),
                            price,
                            size: count,
                            aggressor,
                            is_liquidation: false,
                            trade_id: msg.trade_id.map(str::to_owned),
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: event_ts,
                })
            }
            _ => Ok(FrameKind::Control),
        }
    }

    fn fetch_snapshot(
        &self,
        idx: usize,
    ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
        let ticker = self.tickers.get(idx)?.clone();
        let gateway = self.gateway.clone();
        let endpoints = self.endpoints.clone();
        let clock = Arc::clone(&self.clock);
        Some(Box::pin(async move {
            let ts = now_ns(clock.as_ref());
            fetch_orderbook(&gateway, &endpoints, &ticker, ts)
                .await
                .map(SnapshotOutcome::Book)
        }))
    }
}

/// Builds the Kalshi supervisor.
pub fn supervisor<P: DataHubPublisher + Send + Sync>(
    tickers: &[VenueSymbol],
    endpoints: KalshiEndpoints,
    credentials: KalshiCredentials,
    gateway: HttpGateway,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    clock: Arc<dyn Clock>,
) -> Result<Supervisor<KalshiAdapter, P>, StreamError> {
    let adapter = KalshiAdapter::new(tickers, endpoints, credentials, gateway, Arc::clone(&clock))?;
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
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use rsa::signature::{Keypair as _, Verifier as _};
    use sentinel_core::{MarketTickPayload, StreamState};

    use super::signing::test_keys::{ed25519_pem, rsa_key, rsa_pkcs8_pem, ED25519_SEED};
    use super::*;
    use crate::http::{RawResponse, ScriptedTransport, SecretString};
    use crate::official::clock::FixedClock;
    use crate::stream::test_support::{capture_logs, logged, CapturingPublisher};
    use crate::stream::ws_supervisor::testing::{accept, duplex_connector};

    const TICKER: &str = "KXSYN-26DEC31-T4.25";
    const REST: &str = include_str!("../fixtures/kalshi/rest_orderbook.json");
    const FRAMES: &str = include_str!("../fixtures/kalshi/ws_frames.jsonl");
    const KEY_ID: &str = "key-id-synthetic-0001";

    fn clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock("2026-12-07T00:00:00.123Z".parse().unwrap()))
    }

    fn creds(algorithm: KalshiKeyAlgorithm) -> KalshiCredentials {
        let pem = match algorithm {
            KalshiKeyAlgorithm::Ed25519 => ed25519_pem(),
            KalshiKeyAlgorithm::RsaPss => rsa_pkcs8_pem(),
        };
        KalshiCredentials {
            key_id: SecretString::new(KEY_ID),
            private_key_pem: SecretString::new(pem),
            algorithm,
        }
    }

    fn endpoints() -> KalshiEndpoints {
        KalshiEndpoints {
            rest: "https://kalshi.loopback.test/trade-api/v2".into(),
            ws: "ws://kalshi-ws.loopback.test/trade-api/ws/v2".into(),
        }
    }

    fn gateway(t: &ScriptedTransport) -> HttpGateway {
        HttpGateway::with_transport(Arc::new(t.clone()), read_limiter().unwrap())
    }

    fn adapter(algorithm: KalshiKeyAlgorithm, t: &ScriptedTransport) -> KalshiAdapter {
        KalshiAdapter::new(
            &[VenueSymbol::new(TICKER).unwrap()],
            endpoints(),
            creds(algorithm),
            gateway(t),
            clock(),
        )
        .unwrap()
    }

    #[test]
    fn handshake_headers_verify_for_ed25519_and_rsa_pss() {
        let msg = b"1796601600123GET/trade-api/ws/v2";
        for algorithm in [KalshiKeyAlgorithm::Ed25519, KalshiKeyAlgorithm::RsaPss] {
            let req = adapter(algorithm, &ScriptedTransport::new())
                .request()
                .unwrap();
            assert_eq!(req.header(signing::HEADER_KEY), Some(KEY_ID));
            assert_eq!(req.header(signing::HEADER_TIMESTAMP), Some("1796601600123"));
            let sig = STANDARD
                .decode(req.header(signing::HEADER_SIGNATURE).unwrap())
                .unwrap();
            match algorithm {
                KalshiKeyAlgorithm::Ed25519 => {
                    let public =
                        ed25519_dalek::SigningKey::from_bytes(&ED25519_SEED).verifying_key();
                    let sig = ed25519_dalek::Signature::from_slice(&sig).unwrap();
                    public.verify_strict(msg, &sig).unwrap();
                }
                KalshiKeyAlgorithm::RsaPss => {
                    let verifier = rsa::pss::SigningKey::<sha2::Sha256>::new(rsa_key().clone())
                        .verifying_key();
                    let sig = rsa::pss::Signature::try_from(sig.as_slice()).unwrap();
                    verifier.verify(msg, &sig).unwrap();
                }
            }
            // Neither the request nor the adapter prints the key id or the signature.
            let a = adapter(algorithm, &ScriptedTransport::new());
            let dbg = format!("{req:?} {a:?}");
            assert!(!dbg.contains(KEY_ID), "{dbg}");
            assert!(!dbg.contains(req.header(signing::HEADER_SIGNATURE).unwrap()));
            assert!(dbg.contains("[REDACTED]"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn orderbook_429_without_retry_after_backs_off_from_50ms() {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 429,
            retry_after: None,
            body: vec![],
        });
        t.push(RawResponse::ok(REST));
        let gw = gateway(&t);
        let t0 = tokio::time::Instant::now();
        let book = fetch_orderbook(&gw, &endpoints(), TICKER, 1).await.unwrap();
        let waited = tokio::time::Instant::now() - t0;
        assert!(waited >= Duration::from_millis(50), "{waited:?}");
        assert!(waited < Duration::from_millis(200), "{waited:?}");
        let reqs = t.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].url.as_str(),
            format!("https://kalshi.loopback.test/trade-api/v2/markets/{TICKER}/orderbook")
        );
        assert_eq!(orderbook_request(&endpoints(), TICKER).unwrap().cost, 10);
        // YES book: bids are YES bids, asks are 1 - NO bids.
        assert_eq!(book.bids, [(0.40, 300.0), (0.42, 150.0), (0.44, 120.0)]);
        assert_eq!(book.asks, [(0.50, 80.0), (0.48, 210.0)]);
    }

    #[tokio::test(start_paused = true)]
    async fn ws_snapshot_deltas_trade_and_gap_resubscribe() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok(REST));
        t.push(RawResponse::ok(REST));
        let (_guard, logs) = capture_logs();
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let headers: Arc<Mutex<Vec<String>>> = Arc::default();
        let sup = supervisor(
            &[VenueSymbol::new(TICKER).unwrap()],
            endpoints(),
            creds(KalshiKeyAlgorithm::Ed25519),
            gateway(&t),
            publisher.clone(),
            Arc::new(connector.clone()),
            clock(),
        )
        .unwrap();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let lines: Vec<&str> = FRAMES.lines().collect();
        let mut s1 = accept(&mut servers).await;
        let sub = s1.recv_text().await;
        assert!(sub.contains(r#""channels":["orderbook_delta"]"#) && sub.contains(TICKER));
        let trade_sub = s1.recv_text().await;
        assert!(trade_sub.contains(r#""channels":["trade"]"#));
        for line in &lines[..5] {
            s1.send(line).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        // seq 5 after 3: gap -> resubscribe on a fresh session.
        s1.send(lines[5]).await;
        let mut s2 = accept(&mut servers).await;
        let _ = s2.recv_text().await;
        let _ = s2.recv_text().await;
        s2.send(lines[1]).await;
        s2.send(lines[2]).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        task.abort();
        headers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(
                connector
                    .connects
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|c| c.1.clone()),
            );

        let envs = publisher.envelopes();
        let book: Vec<String> = envs
            .iter()
            .filter(|e| matches!(e.topic, DataHubTopic::PredictionBook(_)))
            .map(|e| match &e.payload {
                MarketTickPayload::BookSnapshot(s) => format!("snap@{}", s.sequence),
                MarketTickPayload::BookDelta(d) => {
                    format!("delta@{}:{}:{}", d.sequence, d.price, d.size)
                }
                MarketTickPayload::Status(s) => format!("{:?}", s.state),
                _ => "other".into(),
            })
            .collect();
        assert_eq!(
            book,
            [
                "Resyncing",
                "snap@0",
                "snap@1",
                "delta@2:0.45:25",
                "delta@3:0.48:0",
                "Resyncing",
                "Stale",
                "Resyncing",
                "snap@0",
                "snap@1",
                "delta@2:0.45:25",
            ]
        );
        let trade = envs
            .iter()
            .find_map(|e| match &e.payload {
                MarketTickPayload::Trade(t) => Some(t.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            (trade.price, trade.size, trade.aggressor),
            (0.46, 12.0, TradeSide::Buy)
        );
        assert_eq!(trade.timestamp_ns, 1_796_601_603_000_000_000);
        assert_eq!(t.requests().len(), 2);
        // The logged handshake never carries the key id or signature.
        for h in headers.lock().unwrap().iter() {
            assert!(!h.contains(KEY_ID), "{h}");
        }
        assert!(envs.iter().any(
            |e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Stale)
        ));
        // Logs carry the host and reasons, never the key id, signature or key material.
        let text = logged(&logs);
        assert!(text.contains("kalshi-ws.loopback.test"), "{text}");
        assert!(text.contains("sequence gap"), "{text}");
        let pem = ed25519_pem();
        assert!(!text.contains(KEY_ID));
        assert!(!text.contains(pem.lines().nth(1).unwrap()));
        assert!(!text.contains("KALSHI-ACCESS-SIGNATURE"));
    }

    #[test]
    fn hostile_cent_prices_are_protocol_errors_not_panics() {
        let is_protocol = |r: Result<BookFrame, StreamError>| {
            matches!(
                r,
                Err(StreamError::Protocol {
                    venue: "kalshi",
                    ..
                })
            )
        };
        for body in [
            r#"{"orderbook":{"no":[[-9223372036854775808,1.0]]}}"#,
            r#"{"orderbook":{"no":[[-1,1.0]]}}"#,
            r#"{"orderbook":{"no":[[101,1.0]]}}"#,
            r#"{"orderbook":{"yes":[[101,1.0]]}}"#,
            r#"{"orderbook":{"yes":[[-5,1.0]]}}"#,
        ] {
            assert!(is_protocol(parse_rest_orderbook(body, 1)), "{body}");
        }
        // The bounds themselves are valid probabilities.
        let edge =
            parse_rest_orderbook(r#"{"orderbook":{"yes":[[0,1.0]],"no":[[100,2.0]]}}"#, 1).unwrap();
        assert_eq!(edge.bids, [(0.0, 1.0)]);
        assert_eq!(edge.asks, [(0.0, 2.0)]);

        let mut a = adapter(KalshiKeyAlgorithm::Ed25519, &ScriptedTransport::new());
        let mut out = Vec::new();
        for frame in [
            format!(
                r#"{{"type":"orderbook_delta","sid":2,"seq":2,"msg":{{"market_ticker":"{TICKER}","price":-9223372036854775808,"delta":1,"side":"no"}}}}"#
            ),
            format!(
                r#"{{"type":"orderbook_delta","sid":2,"seq":2,"msg":{{"market_ticker":"{TICKER}","price":101,"delta":1,"side":"yes"}}}}"#
            ),
            format!(
                r#"{{"type":"orderbook_snapshot","sid":2,"seq":1,"msg":{{"market_ticker":"{TICKER}","yes":[[40,1]],"no":[[-9223372036854775808,1]]}}}}"#
            ),
            format!(
                r#"{{"type":"trade","sid":3,"msg":{{"market_ticker":"{TICKER}","yes_price":101,"count":1}}}}"#
            ),
        ] {
            let r = a.parse(&frame, &mut out);
            assert!(
                matches!(
                    r,
                    Err(StreamError::Protocol {
                        venue: "kalshi",
                        ..
                    })
                ),
                "{frame}: {r:?}"
            );
        }
        // No partial event leaks out of a rejected frame.
        assert!(out.is_empty());

        // Like the book arms, a trade for an unsubscribed ticker is ignored
        // before its price is checked.
        let r = a.parse(
            r#"{"type":"trade","sid":3,"msg":{"market_ticker":"OTHER-TICKER","yes_price":101,"count":1}}"#,
            &mut out,
        );
        assert!(matches!(r, Ok(FrameKind::Data { .. })), "{r:?}");
        assert!(out.is_empty());
    }
}
