//! Hyperliquid perpetuals connector (SPEC-0007 §4.4).
//!
//! | Channel          | Published as                                                   |
//! |------------------|----------------------------------------------------------------|
//! | `l2Book`         | `BookSnapshot` (every message is a full book: it *is* the resync) |
//! | `trades`         | `Trade`                                                        |
//! | `activeAssetCtx` | `PerpStats` (`markPx`, `oraclePx` as index, OI, hourly funding)  |
//!
//! The info API is POST-only and the gateway is GET-only, so metadata (`meta`:
//! `szDecimals`) travels as a WebSocket `post` request: **no REST calls**. Books are
//! ignored until the coin's `szDecimals` is known, because the tick grid
//! ([`TickRule::HyperliquidSigFigs`]) depends on it. The client sends
//! `{"method":"ping"}` every 20 s (the server drops connections after 60 s without a
//! client message), and every outbound frame is charged to the 1,200-per-minute
//! WebSocket budget.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::{
    DataHubTopic, InstrumentKey, PerpStatsUpdate, ProviderId, TradeSide, TradeTick,
    VenueInstrumentKey, VenueSymbol,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::official::clock::Clock;
use crate::rate_limit::RateLimiter;
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{
    funding, parse_decimal, LotMultiplier, TickRule, Units, HYPERLIQUID_FUNDING_SECS,
};
use crate::stream::ws_supervisor::{
    now_ns, BookFrame, FrameKind, Heartbeat, InstrumentSpec, SeqRule, Supervisor, SupervisorConfig,
    VenueAdapter, VenueEvent, WsConnector, WsRequest,
};
use sentinel_core::DataHubPublisher;

/// Provider id.
pub const VENUE: &str = "hyperliquid";
/// Production WebSocket endpoint.
pub const WS_URL: &str = "wss://api.hyperliquid.xyz/ws";
/// Client ping period.
pub const PING_EVERY: Duration = Duration::from_secs(20);
/// Client ping payload.
pub const PING: &str = r#"{"method":"ping"}"#;
/// WebSocket message budget per minute.
pub const MESSAGES_PER_MINUTE: u32 = 1_200;
/// Burst of the message budget.
pub const MESSAGE_BURST: u32 = 20;

/// WebSocket message limiter (1,200 per minute), charged for every outbound frame.
pub fn message_limiter() -> Result<RateLimiter, ProviderError> {
    RateLimiter::gcra_fixed_window(MESSAGES_PER_MINUTE, Duration::from_secs(60), MESSAGE_BURST)
}

fn ms_ns(ms: i64) -> i64 {
    ms.saturating_mul(1_000_000)
}

/// HIP-3 dex of a coin (`""` for the main perp dex).
fn dex_of(coin: &str) -> &str {
    coin.split_once(':').map_or("", |(dex, _)| dex)
}

/// Next hourly funding instant strictly after `now_ns` (funding settles on the hour).
fn next_hour_ns(now_ns: i64) -> i64 {
    const HOUR_NS: i64 = 3_600 * 1_000_000_000;
    now_ns
        .div_euclid(HOUR_NS)
        .saturating_add(1)
        .saturating_mul(HOUR_NS)
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    channel: &'a str,
    #[serde(borrow, default)]
    data: Option<sonic_rs::LazyValue<'a>>,
}

#[derive(Deserialize)]
struct Level<'a> {
    #[serde(borrow)]
    px: &'a str,
    #[serde(borrow)]
    sz: &'a str,
}

#[derive(Deserialize)]
struct L2Book<'a> {
    #[serde(borrow)]
    coin: &'a str,
    time: i64,
    #[serde(borrow)]
    levels: (Vec<Level<'a>>, Vec<Level<'a>>),
}

#[derive(Deserialize)]
struct Trade<'a> {
    #[serde(borrow)]
    coin: &'a str,
    #[serde(borrow)]
    side: &'a str,
    #[serde(borrow)]
    px: &'a str,
    #[serde(borrow)]
    sz: &'a str,
    time: i64,
    #[serde(default)]
    tid: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetCtx<'a> {
    #[serde(borrow, default)]
    mark_px: Option<&'a str>,
    #[serde(borrow, default)]
    oracle_px: Option<&'a str>,
    #[serde(borrow, default)]
    open_interest: Option<&'a str>,
    #[serde(borrow, default)]
    funding: Option<&'a str>,
}

#[derive(Deserialize)]
struct ActiveAssetCtx<'a> {
    #[serde(borrow)]
    coin: &'a str,
    #[serde(borrow)]
    ctx: AssetCtx<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UniverseEntry<'a> {
    #[serde(borrow)]
    name: &'a str,
    sz_decimals: u8,
}

#[derive(Deserialize)]
struct MetaPayload<'a> {
    #[serde(borrow)]
    universe: Vec<UniverseEntry<'a>>,
}

#[derive(Deserialize)]
struct PostResponse<'a> {
    #[serde(borrow, rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    payload: sonic_rs::LazyValue<'a>,
}

#[derive(Deserialize)]
struct Post<'a> {
    id: u64,
    #[serde(borrow)]
    response: PostResponse<'a>,
}

fn from_raw<'a, T: Deserialize<'a>>(raw: &'a str, what: &str) -> Result<T, StreamError> {
    sonic_rs::from_str(raw).map_err(|_| StreamError::protocol(VENUE, format!("malformed {what}")))
}

fn levels(raw: &[Level<'_>]) -> Result<Vec<(f64, f64)>, StreamError> {
    raw.iter()
        .map(|l| Ok((parse_decimal(VENUE, l.px)?, parse_decimal(VENUE, l.sz)?)))
        .collect()
}

/// Hyperliquid adapter.
pub struct HyperliquidAdapter {
    provider: ProviderId,
    url: String,
    clock: Arc<dyn Clock>,
    specs: Vec<InstrumentSpec>,
    /// Venue keys by instrument index, resolved once (never rebuilt per frame).
    keys: Vec<VenueInstrumentKey>,
    coins: Vec<String>,
    by_coin: HashMap<String, usize>,
    /// Dexes whose `meta` is requested; the `post` id is the index + 1.
    dexes: Vec<String>,
    /// `szDecimals` once `meta` arrived.
    sz_decimals: Vec<Option<u8>>,
    limiter: RateLimiter,
}

impl std::fmt::Debug for HyperliquidAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HyperliquidAdapter")
            .field("coins", &self.coins)
            .finish_non_exhaustive()
    }
}

impl HyperliquidAdapter {
    /// Adapter for native coin names (`BTC`, `kPEPE`, `xyz:TSLA`).
    pub fn new(
        coins: &[VenueSymbol],
        url: &str,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, StreamError> {
        let provider = ProviderId::new(VENUE)?;
        let mut specs = Vec::new();
        let mut keys = Vec::new();
        let mut names = Vec::new();
        let mut by_coin = HashMap::new();
        let mut dexes: Vec<String> = Vec::new();
        for coin in coins {
            if by_coin.contains_key(coin.as_str()) {
                continue;
            }
            let key = VenueInstrumentKey::new(provider.clone(), coin.clone());
            by_coin.insert(coin.as_str().to_owned(), specs.len());
            names.push(coin.as_str().to_owned());
            let dex = dex_of(coin.as_str());
            if !dexes.iter().any(|d| d == dex) {
                dexes.push(dex.to_owned());
            }
            keys.push(key.clone());
            specs.push(InstrumentSpec {
                key: InstrumentKey::Venue(key.clone()),
                topics: [
                    Some(DataHubTopic::PerpBook(key.clone())),
                    Some(DataHubTopic::PerpTrade(key.clone())),
                    Some(DataHubTopic::PerpStats(key)),
                ],
                units: Units::new(LotMultiplier::from_symbol(VENUE, coin.as_str())),
                // Placeholder until `meta`: books are ignored before then.
                tick: TickRule::HyperliquidSigFigs { sz_decimals: 0 },
            });
        }
        let sz_decimals = vec![None; specs.len()];
        Ok(Self {
            provider,
            url: url.to_owned(),
            clock,
            specs,
            keys,
            coins: names,
            by_coin,
            dexes,
            sz_decimals,
            limiter: message_limiter()?,
        })
    }

    fn idx(&self, coin: &str) -> Option<usize> {
        self.by_coin.get(coin).copied()
    }

    /// `post` info `meta` request of one dex.
    fn meta_request(id: usize, dex: &str) -> String {
        if dex.is_empty() {
            format!(
                r#"{{"method":"post","id":{id},"request":{{"type":"info","payload":{{"type":"meta"}}}}}}"#
            )
        } else {
            format!(
                r#"{{"method":"post","id":{id},"request":{{"type":"info","payload":{{"type":"meta","dex":"{dex}"}}}}}}"#
            )
        }
    }

    fn on_meta(&mut self, post: &Post<'_>, out: &mut Vec<VenueEvent>) -> Result<(), StreamError> {
        if post.response.kind != "info" {
            return Ok(());
        }
        let Some(dex) = usize::try_from(post.id)
            .ok()
            .and_then(|id| id.checked_sub(1))
            .and_then(|i| self.dexes.get(i))
            .cloned()
        else {
            return Ok(());
        };
        let meta: MetaPayload<'_> = from_raw(post.response.payload.as_raw_str(), "meta")?;
        for entry in meta.universe {
            // HIP-3 universes may list names with or without the `dex:` prefix.
            let idx = self.idx(entry.name).or_else(|| {
                (!dex.is_empty())
                    .then(|| self.idx(&format!("{dex}:{}", entry.name)))
                    .flatten()
            });
            if let Some(idx) = idx {
                let rule = TickRule::HyperliquidSigFigs {
                    sz_decimals: entry.sz_decimals,
                };
                rule.validate(VENUE)?;
                self.sz_decimals[idx] = Some(entry.sz_decimals);
                out.push(VenueEvent::Tick { idx, rule });
            }
        }
        Ok(())
    }
}

impl VenueAdapter for HyperliquidAdapter {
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
        WsRequest::new(&self.url)
    }

    fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
        let mut frames: Vec<String> = self
            .dexes
            .iter()
            .enumerate()
            .map(|(i, dex)| Self::meta_request(i + 1, dex))
            .collect();
        for (idx, coin) in self.coins.iter().enumerate() {
            if !active.get(idx).copied().unwrap_or(false) {
                continue;
            }
            for kind in ["l2Book", "trades", "activeAssetCtx"] {
                frames.push(format!(
                    r#"{{"method":"subscribe","subscription":{{"type":"{kind}","coin":"{coin}"}}}}"#
                ));
            }
        }
        frames
    }

    fn unsubscribe_frames(&self, idx: usize) -> Vec<String> {
        let Some(coin) = self.coins.get(idx) else {
            return Vec::new();
        };
        ["l2Book", "trades", "activeAssetCtx"]
            .iter()
            .map(|kind| {
                format!(
                    r#"{{"method":"unsubscribe","subscription":{{"type":"{kind}","coin":"{coin}"}}}}"#
                )
            })
            .collect()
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
        false
    }

    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError> {
        let env: Envelope<'_> = from_raw(text, "frame")?;
        let raw = env
            .data
            .as_ref()
            .map_or("null", sonic_rs::LazyValue::as_raw_str);
        match env.channel {
            "l2Book" => {
                let b: L2Book<'_> = from_raw(raw, "l2Book")?;
                let ts = ms_ns(b.time);
                if let Some(idx) = self.idx(b.coin) {
                    if self.sz_decimals[idx].is_some() {
                        out.push(VenueEvent::Snapshot {
                            idx,
                            frame: BookFrame {
                                timestamp_ns: ts,
                                sequence: u64::try_from(b.time).unwrap_or(0),
                                bids: levels(&b.levels.0)?,
                                asks: levels(&b.levels.1)?,
                            },
                        });
                    }
                }
                Ok(FrameKind::Data {
                    event_time_ns: Some(ts),
                })
            }
            "trades" => {
                let trades: Vec<Trade<'_>> = from_raw(raw, "trades")?;
                let mut newest = None;
                for t in trades {
                    let ts = ms_ns(t.time);
                    newest = newest.max(Some(ts));
                    let Some(idx) = self.idx(t.coin) else {
                        continue;
                    };
                    let units = self.specs[idx].units;
                    out.push(VenueEvent::Trade {
                        idx,
                        trade: TradeTick {
                            instrument: self.specs[idx].key.clone(),
                            timestamp_ns: ts,
                            price: units.price(parse_decimal(VENUE, t.px)?),
                            size: units.size(parse_decimal(VENUE, t.sz)?),
                            // `side` is the aggressor: `B` bid (buy), `A` ask (sell).
                            aggressor: match t.side {
                                "B" => TradeSide::Buy,
                                "A" => TradeSide::Sell,
                                _ => TradeSide::Unknown,
                            },
                            is_liquidation: false,
                            trade_id: t.tid.map(|id| id.to_string()),
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: newest,
                })
            }
            "activeAssetCtx" => {
                let a: ActiveAssetCtx<'_> = from_raw(raw, "activeAssetCtx")?;
                if let Some(idx) = self.idx(a.coin) {
                    let units = self.specs[idx].units;
                    let now = now_ns(self.clock.as_ref());
                    let price = |v: Option<&str>| {
                        v.map(|p| parse_decimal(VENUE, p).map(|x| units.price(x)))
                            .transpose()
                    };
                    let funding = match a.ctx.funding {
                        Some(r) => Some(funding(
                            parse_decimal(VENUE, r)?,
                            HYPERLIQUID_FUNDING_SECS,
                            Some(next_hour_ns(now)),
                        )?),
                        None => None,
                    };
                    out.push(VenueEvent::Stats {
                        idx,
                        stats: PerpStatsUpdate {
                            instrument: self.keys[idx].clone(),
                            // The channel carries no event time.
                            timestamp_ns: now,
                            mark_price: price(a.ctx.mark_px)?,
                            index_price: price(a.ctx.oracle_px)?,
                            open_interest_base: a
                                .ctx
                                .open_interest
                                .map(|q| parse_decimal(VENUE, q).map(|x| units.size(x)))
                                .transpose()?,
                            funding,
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: None,
                })
            }
            "post" => {
                let post: Post<'_> = from_raw(raw, "post response")?;
                self.on_meta(&post, out)?;
                Ok(FrameKind::Control)
            }
            // `subscriptionResponse`, `pong`, `error` and unknown channels.
            _ => Ok(FrameKind::Control),
        }
    }

    fn send_limiter(&self) -> Option<RateLimiter> {
        Some(self.limiter.clone())
    }
}

/// Builds the Hyperliquid supervisor.
pub fn supervisor<P: DataHubPublisher + Send + Sync>(
    coins: &[VenueSymbol],
    url: &str,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    clock: Arc<dyn Clock>,
) -> Result<Supervisor<HyperliquidAdapter, P>, StreamError> {
    let adapter = HyperliquidAdapter::new(coins, url, Arc::clone(&clock))?;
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
    use crate::official::clock::FixedClock;
    use crate::stream::test_support::CapturingPublisher;
    use crate::stream::ws_supervisor::testing::{accept, duplex_connector};
    use crate::stream::ws_supervisor::SupervisorStats;

    const FRAMES: &str = include_str!("../../fixtures/hyperliquid/ws_frames.jsonl");

    fn clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock("2026-12-07T00:00:02Z".parse().unwrap()))
    }

    fn sym(s: &str) -> VenueSymbol {
        VenueSymbol::new(s).unwrap()
    }

    #[test]
    fn meta_requests_cover_every_dex_and_pings_every_20s() {
        let a = HyperliquidAdapter::new(
            &[sym("BTC"), sym("xyz:TSLA"), sym("kPEPE")],
            WS_URL,
            clock(),
        )
        .unwrap();
        let frames = a.subscribe_frames(&[true, false, true]);
        assert_eq!(
            frames[0],
            r#"{"method":"post","id":1,"request":{"type":"info","payload":{"type":"meta"}}}"#
        );
        assert_eq!(
            frames[1],
            r#"{"method":"post","id":2,"request":{"type":"info","payload":{"type":"meta","dex":"xyz"}}}"#
        );
        assert_eq!(frames.len(), 2 + 6, "{frames:?}");
        assert!(frames
            .iter()
            .all(|f| !f.contains("TSLA") || f.contains("post")));
        assert_eq!(
            a.heartbeat(),
            Heartbeat::ClientText {
                every: Duration::from_secs(20),
                payload: r#"{"method":"ping"}"#
            }
        );
        assert!(!a.rest_resync());
        assert_eq!(
            next_hour_ns(1_796_601_602_000_000_000),
            1_796_605_200_000_000_000
        );
    }

    #[tokio::test(start_paused = true)]
    async fn channels_normalize_ticks_units_and_hourly_funding_without_rest() {
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = supervisor(
            &[sym("BTC"), sym("kPEPE")],
            "ws://api.loopback.test/ws",
            publisher.clone(),
            Arc::new(connector.clone()),
            clock(),
        )
        .unwrap();
        let stats = sup.stats();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        let start = tokio::time::Instant::now();
        let mut sent = Vec::new();
        for _ in 0..7 {
            sent.push(s.recv_text().await);
        }
        assert!(sent[0].contains(r#""type":"meta""#), "{sent:?}");
        assert!(sent
            .iter()
            .any(|f| f.contains(r#""type":"l2Book","coin":"kPEPE""#)));
        assert!(sent
            .iter()
            .any(|f| f.contains(r#""type":"activeAssetCtx","coin":"BTC""#)));
        // An l2Book before `meta` is ignored (unknown tick grid).
        s.send(FRAMES.lines().nth(2).unwrap()).await;
        for line in FRAMES.lines() {
            s.send(line).await;
        }
        // Client ping after 20 s; the session is still up (only 20 s of data silence).
        assert_eq!(s.recv_text().await, r#"{"method":"ping"}"#);
        assert_eq!(start.elapsed(), Duration::from_secs(20));
        task.abort();

        assert_eq!(SupervisorStats::get(&stats.off_tick_frames), 1);
        let envs = publisher.envelopes();
        let btc: VenueInstrumentKey = "hyperliquid:BTC".parse().unwrap();
        let btc_book: Vec<String> = envs
            .iter()
            .filter(|e| e.topic == DataHubTopic::PerpBook(btc.clone()))
            .map(|e| match &e.payload {
                MarketTickPayload::BookSnapshot(s) => format!("snap:{}", s.bids.len()),
                MarketTickPayload::Status(s) => format!("{:?}", s.state),
                _ => "other".into(),
            })
            .collect();
        // Resyncing → the first WS snapshot → the off-tick snapshot (78,000.5 on a 1.00
        // grid) is rejected and the book resyncs from the next WS snapshot.
        assert_eq!(
            btc_book[..3],
            ["Resyncing", "snap:3", "Resyncing"],
            "{btc_book:?}"
        );
        assert_eq!(btc_book.iter().filter(|s| s.starts_with("snap")).count(), 1);

        let trades: Vec<&TradeTick> = envs
            .iter()
            .filter_map(|e| match &e.payload {
                MarketTickPayload::Trade(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(trades.len(), 3);
        assert_eq!(
            (trades[0].aggressor, trades[1].aggressor),
            (TradeSide::Buy, TradeSide::Sell)
        );
        assert_eq!(trades[0].trade_id.as_deref(), Some("900001"));
        // kPEPE: per-coin price, base-unit size.
        assert_eq!(trades[2].price, 0.012_346 / 1_000.0);
        assert_eq!(trades[2].size, 400_000.0);

        let st = envs
            .iter()
            .find_map(|e| match &e.payload {
                MarketTickPayload::PerpStats(s) => Some(s),
                _ => None,
            })
            .unwrap();
        let f = st.funding.unwrap();
        assert_eq!((f.raw_rate, f.interval_secs), (0.000_012_5, 3_600));
        assert!((f.rate_8h - 0.0001).abs() < 1e-15, "{}", f.rate_8h);
        assert!((f.apr - 0.1095).abs() < 1e-12, "{}", f.apr);
        assert_eq!(st.mark_price, Some(78_000.5));
        assert_eq!(st.index_price, Some(77_998.0));
        assert_eq!(st.open_interest_base, Some(1_234.5));
        // The pre-resolved key, not one rebuilt from the frame's coin.
        let btc: VenueInstrumentKey = "hyperliquid:BTC".parse().unwrap();
        assert_eq!(st.instrument, btc);

        let pepe: VenueInstrumentKey = "hyperliquid:kPEPE".parse().unwrap();
        let snap = envs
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
        assert_eq!(snap.bids[0].price, 0.012_345 / 1_000.0);
        assert_eq!(snap.bids[0].size, 1_000_000.0);
        assert_eq!(snap.asks[0].size, 2_500_000.0);
        assert!(envs
            .iter()
            .filter(|e| !matches!(e.payload, MarketTickPayload::Status(_)))
            .all(|e| e.freshness == FreshnessBadge::Live));
        assert!(envs.iter().any(
            |e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Resyncing)
        ));
    }
}
