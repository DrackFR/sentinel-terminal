//! Finnhub free-tier WebSocket connector (SPEC-0007 §4.5): US equity trades only.
//!
//! * **BYOK:** the token travels in the URL query (`wss://ws.finnhub.io?token=…`), built
//!   by [`finnhub_ws_url`] from a [`SecretString`] at the last moment. Logs carry the
//!   host only; the supervisor never prints the URL.
//! * **Cap:** at most [`MAX_SYMBOLS`] unique symbols per connector, checked before any
//!   I/O ([`StreamError::SubscriptionLimitExceeded`]).
//! * **Rule D1:** symbols resolve once, at construction, through
//!   [`EntityResolver::resolve_vendor_ticker`]; only trusted (deterministic) mappings are
//!   accepted, anything else fails with [`ProviderError::Unresolved`].
//! * `trade` frames become `TradeTick { instrument: Figi, aggressor: Unknown }` on
//!   `market:trade:<FIGI>`. The free feed carries no quotes, so none are fabricated.
//!   `ping` frames are control traffic.

use std::collections::HashMap;
use std::sync::Arc;

use sentinel_core::{
    DataHubPublisher, DataHubTopic, EntityResolver, InstrumentKey, ProviderId, TradeSide, TradeTick,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::SecretString;
use crate::official::clock::Clock;
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{TickRule, Units};
use crate::stream::ws_supervisor::{
    FrameKind, Heartbeat, InstrumentSpec, SeqRule, Supervisor, SupervisorConfig, VenueAdapter,
    VenueEvent, WsConnector, WsRequest,
};

/// Provider id.
pub const VENUE: &str = "finnhub";
/// Production WebSocket endpoint (token appended as `?token=`).
pub const WS_BASE: &str = "wss://ws.finnhub.io";
/// Free-tier simultaneous symbol cap.
pub const MAX_SYMBOLS: usize = 50;

/// Percent-encodes everything outside RFC 3986 unreserved characters.
fn encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The only place the token meets the URL: `<base>/?token=<token>`, kept secret.
///
/// An empty path is written as `/` (`wss://ws.finnhub.io/?token=…`, equivalent to the
/// documented `wss://ws.finnhub.io?token=…`) so the handshake request line is valid.
#[must_use]
pub fn finnhub_ws_url(base: &str, token: &SecretString) -> SecretString {
    let after_scheme = base.split_once("://").map_or(base, |(_, rest)| rest);
    let slash = if after_scheme.contains('/') { "" } else { "/" };
    SecretString::new(format!(
        "{base}{slash}?token={}",
        encode_query_value(token.expose())
    ))
}

#[derive(Deserialize)]
struct Frame<'a> {
    #[serde(borrow, rename = "type")]
    kind: &'a str,
    #[serde(borrow, default)]
    data: Option<Vec<Trade<'a>>>,
}

#[derive(Deserialize)]
struct Trade<'a> {
    #[serde(borrow, rename = "s")]
    symbol: &'a str,
    #[serde(rename = "p")]
    price: f64,
    #[serde(rename = "v")]
    volume: f64,
    #[serde(rename = "t")]
    time_ms: i64,
}

/// Finnhub adapter.
pub struct FinnhubAdapter {
    provider: ProviderId,
    base: String,
    token: SecretString,
    symbols: Vec<String>,
    by_symbol: HashMap<String, usize>,
    specs: Vec<InstrumentSpec>,
}

impl std::fmt::Debug for FinnhubAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FinnhubAdapter")
            .field("symbols", &self.symbols)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl FinnhubAdapter {
    /// Checks the cap, then resolves every symbol to its FIGI (no network I/O).
    pub fn new(
        symbols: &[&str],
        base: &str,
        token: SecretString,
        resolver: &dyn EntityResolver,
    ) -> Result<Self, StreamError> {
        let mut unique: Vec<&str> = Vec::new();
        for s in symbols {
            if !unique.contains(s) {
                unique.push(s);
            }
        }
        if unique.len() > MAX_SYMBOLS {
            return Err(StreamError::SubscriptionLimitExceeded {
                max: MAX_SYMBOLS,
                requested: unique.len(),
            });
        }
        let provider = ProviderId::new(VENUE)?;
        let mut specs = Vec::with_capacity(unique.len());
        let mut by_symbol = HashMap::new();
        for symbol in &unique {
            let mapping = resolver
                .resolve_vendor_ticker(&provider, symbol)?
                .filter(sentinel_core::VendorTickerMapping::is_trusted)
                .ok_or_else(|| ProviderError::Unresolved {
                    provider: VENUE,
                    symbol: (*symbol).to_owned(),
                })?;
            by_symbol.insert((*symbol).to_owned(), specs.len());
            specs.push(InstrumentSpec {
                key: InstrumentKey::Figi(mapping.figi.clone()),
                topics: [None, Some(DataHubTopic::MarketTrade(mapping.figi)), None],
                units: Units::identity(),
                // No book: the rule is never consulted.
                tick: TickRule::Fixed { tick: 0.0001 },
            });
        }
        Ok(Self {
            provider,
            base: base.to_owned(),
            token,
            symbols: unique.iter().map(|s| (*s).to_owned()).collect(),
            by_symbol,
            specs,
        })
    }
}

impl VenueAdapter for FinnhubAdapter {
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
        WsRequest::with_secret_url(&finnhub_ws_url(&self.base, &self.token))
    }

    /// The symbol is JSON-encoded (`sonic_rs`), never interpolated raw: a symbol that
    /// cannot be encoded is skipped.
    fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
        self.symbols
            .iter()
            .enumerate()
            .filter(|(i, _)| active.get(*i).copied().unwrap_or(false))
            .filter_map(|(_, s)| sonic_rs::to_string(s).ok())
            .map(|q| format!(r#"{{"type":"subscribe","symbol":{q}}}"#))
            .collect()
    }

    fn unsubscribe_frames(&self, idx: usize) -> Vec<String> {
        self.symbols
            .get(idx)
            .and_then(|s| sonic_rs::to_string(s).ok())
            .map(|q| vec![format!(r#"{{"type":"unsubscribe","symbol":{q}}}"#)])
            .unwrap_or_default()
    }

    fn heartbeat(&self) -> Heartbeat {
        Heartbeat::ServerPing
    }

    fn seq_rule(&self) -> SeqRule {
        SeqRule::Unsequenced
    }

    fn rest_resync(&self) -> bool {
        false
    }

    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError> {
        let frame: Frame<'_> = sonic_rs::from_str(text)
            .map_err(|_| StreamError::protocol(VENUE, "malformed frame"))?;
        match frame.kind {
            "trade" => {
                let mut newest = None;
                for t in frame.data.unwrap_or_default() {
                    if !(t.price.is_finite() && t.price > 0.0 && t.volume.is_finite()) {
                        return Err(StreamError::protocol(VENUE, "non-finite trade"));
                    }
                    let ts = t.time_ms.saturating_mul(1_000_000);
                    newest = newest.max(Some(ts));
                    let Some(&idx) = self.by_symbol.get(t.symbol) else {
                        continue;
                    };
                    out.push(VenueEvent::Trade {
                        idx,
                        trade: TradeTick {
                            instrument: self.specs[idx].key.clone(),
                            timestamp_ns: ts,
                            price: t.price,
                            size: t.volume,
                            aggressor: TradeSide::Unknown,
                            is_liquidation: false,
                            trade_id: None,
                        },
                    });
                }
                Ok(FrameKind::Data {
                    event_time_ns: newest,
                })
            }
            "error" => Err(StreamError::protocol(VENUE, "venue error frame")),
            // `ping` and anything else are control traffic.
            _ => Ok(FrameKind::Control),
        }
    }
}

/// Builds the Finnhub supervisor (cap and resolution happen before any I/O).
pub fn supervisor<P: DataHubPublisher + Send + Sync>(
    symbols: &[&str],
    token: SecretString,
    resolver: &dyn EntityResolver,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    clock: Arc<dyn Clock>,
) -> Result<Supervisor<FinnhubAdapter, P>, StreamError> {
    let adapter = FinnhubAdapter::new(symbols, WS_BASE, token, resolver)?;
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
    use std::time::Duration;

    use sentinel_core::{
        CoreError, EntityNode, Figi, FreshnessBadge, InstrumentNode, Lei, MarketTickPayload,
        VendorTickerMapping,
    };

    use super::*;
    use crate::official::clock::FixedClock;
    use crate::stream::test_support::{capture_logs, logged, CapturingPublisher};
    use crate::stream::ws_supervisor::testing::{accept, duplex_connector};
    use crate::stream::ws_supervisor::SupervisorStats;

    const FRAMES: &str = include_str!("../fixtures/finnhub/ws_frames.jsonl");
    /// Obviously fake test token (never a real credential).
    const TOKEN: &str = "test-token-zz9 9/x";

    struct Resolver;

    impl EntityResolver for Resolver {
        fn resolve_vendor_ticker(
            &self,
            provider: &ProviderId,
            vendor_symbol: &str,
        ) -> Result<Option<VendorTickerMapping>, CoreError> {
            assert_eq!(provider.as_str(), "finnhub");
            let figi = match vendor_symbol {
                "AAPL" => "BBG000B9XRY4",
                "IBM" => "BBG000BLNNH6",
                "PEND" => {
                    return Ok(Some(VendorTickerMapping::fuzzy_candidate(
                        provider.clone(),
                        vendor_symbol,
                        Figi::parse("BBG000B9XRY4")?,
                        0.6,
                    )))
                }
                s if s.starts_with("SYM") => "BBG000B9XRY4",
                _ => return Ok(None),
            };
            Ok(Some(VendorTickerMapping::deterministic(
                provider.clone(),
                vendor_symbol,
                Figi::parse(figi)?,
            )))
        }
        fn instrument(&self, _: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
            Ok(None)
        }
        fn entity_by_lei(&self, _: &Lei) -> Result<Option<EntityNode>, CoreError> {
            Ok(None)
        }
    }

    fn secret() -> SecretString {
        SecretString::new(TOKEN)
    }

    #[test]
    fn fifty_one_unique_symbols_fail_before_any_io() {
        let names: Vec<String> = (0..51).map(|i| format!("SYM{i}")).collect();
        let mut symbols: Vec<&str> = names.iter().map(String::as_str).collect();
        symbols.push("SYM0"); // duplicates do not count
        let (connector, _servers) = duplex_connector();
        let err = supervisor(
            &symbols,
            secret(),
            &Resolver,
            CapturingPublisher::new(),
            Arc::new(connector.clone()),
            Arc::new(FixedClock("2026-12-07T00:00:00Z".parse().unwrap())),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            StreamError::SubscriptionLimitExceeded {
                max: 50,
                requested: 51
            }
        ));
        assert!(connector.connects.lock().unwrap().is_empty());
        assert!(FinnhubAdapter::new(&symbols[..50], WS_BASE, secret(), &Resolver).is_ok());
    }

    #[test]
    fn unresolved_or_untrusted_symbols_fail_the_subscription() {
        for bad in ["NOPE", "PEND"] {
            let err =
                FinnhubAdapter::new(&["AAPL", bad], WS_BASE, secret(), &Resolver).unwrap_err();
            assert!(
                matches!(&err, StreamError::Provider(ProviderError::Unresolved { provider: "finnhub", symbol }) if symbol == bad),
                "{err:?}"
            );
        }
    }

    #[test]
    fn token_url_is_built_once_and_encoded() {
        let url = finnhub_ws_url(WS_BASE, &secret());
        assert_eq!(
            url.expose(),
            "wss://ws.finnhub.io/?token=test-token-zz9%209%2Fx"
        );
        assert!(!format!("{url:?}").contains("zz9"));
        let a = FinnhubAdapter::new(&["AAPL"], WS_BASE, secret(), &Resolver).unwrap();
        assert!(!format!("{a:?}").contains("zz9"));
        assert_eq!(
            finnhub_ws_url("ws://h.test/ws", &secret()).expose(),
            "ws://h.test/ws?token=test-token-zz9%209%2Fx"
        );
        let req = a.request().unwrap();
        assert_eq!(req.host(), "ws.finnhub.io");
        assert!(!req.loggable().contains("token"));
        assert!(!format!("{req:?}").contains("zz9"));
    }

    #[tokio::test(start_paused = true)]
    async fn trades_publish_on_figi_topics_and_the_token_never_reaches_logs() {
        let (_guard, logs) = capture_logs();
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let adapter = FinnhubAdapter::new(
            &["AAPL", "IBM", "AAPL"],
            "ws://ws.finnhub.loopback.test",
            secret(),
            &Resolver,
        )
        .unwrap();
        let sup = Supervisor::new(
            adapter,
            publisher.clone(),
            Arc::new(connector.clone()),
            Arc::new(FixedClock("2026-12-07T00:00:02Z".parse().unwrap())),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        assert_eq!(
            s.recv_text().await,
            r#"{"type":"subscribe","symbol":"AAPL"}"#
        );
        assert_eq!(
            s.recv_text().await,
            r#"{"type":"subscribe","symbol":"IBM"}"#
        );
        for line in FRAMES.lines() {
            s.send(line).await;
        }
        // Silence > 30 s: stale, reconnect (token re-sent only inside the handshake).
        tokio::time::sleep(Duration::from_secs(31)).await;
        let _s2 = accept(&mut servers).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        task.abort();

        assert_eq!(SupervisorStats::get(&stats.parse_errors), 1); // the error frame
        let envs = publisher.envelopes();
        let trades: Vec<(String, &TradeTick)> = envs
            .iter()
            .filter_map(|e| match &e.payload {
                MarketTickPayload::Trade(t) => Some((e.topic.to_string(), t)),
                _ => None,
            })
            .collect();
        assert_eq!(trades.len(), 3, "MSFT is not subscribed");
        assert_eq!(trades[0].0, "market:trade:BBG000B9XRY4");
        assert_eq!(trades[1].0, "market:trade:BBG000BLNNH6");
        let t = trades[0].1;
        assert_eq!(
            t.instrument,
            InstrumentKey::Figi(Figi::parse("BBG000B9XRY4").unwrap())
        );
        assert_eq!(
            (t.price, t.size, t.aggressor),
            (231.47, 100.0, TradeSide::Unknown)
        );
        assert_eq!(t.timestamp_ns, 1_796_601_600_123_000_000);
        assert_eq!(trades[2].1.size, 0.5);
        assert!(envs
            .iter()
            .filter(|e| matches!(e.payload, MarketTickPayload::Trade(_)))
            .all(|e| e.freshness == FreshnessBadge::Live));
        assert!(!envs.iter().any(|e| matches!(
            e.payload,
            MarketTickPayload::BookSnapshot(_) | MarketTickPayload::BookDelta(_)
        )));

        let text = logged(&logs);
        assert!(text.contains("ws.finnhub.loopback.test"), "{text}");
        for leak in ["zz9", "token=", "test-token"] {
            assert!(!text.contains(leak), "leaked {leak}: {text}");
        }
        // The connector itself only ever sees the redacted request form.
        let seen = connector.connects.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|(_, r)| !r.contains("zz9")));
    }

    #[test]
    fn subscribe_frames_escape_symbols() {
        let hostile = r#"SYM"X\Y"#;
        let a = FinnhubAdapter::new(&["AAPL", hostile], WS_BASE, secret(), &Resolver).unwrap();
        let subs = a.subscribe_frames(&[true, true]);
        assert_eq!(subs[0], r#"{"type":"subscribe","symbol":"AAPL"}"#);
        let unsub = a.unsubscribe_frames(1);
        assert_eq!(unsub.len(), 1);
        for (frame, kind) in [(&subs[1], "subscribe"), (&unsub[0], "unsubscribe")] {
            let v: HashMap<String, String> = sonic_rs::from_str(frame).unwrap();
            assert_eq!(
                v.get("symbol").map(String::as_str),
                Some(hostile),
                "{frame}"
            );
            assert_eq!(v.get("type").map(String::as_str), Some(kind), "{frame}");
            assert_eq!(v.len(), 2, "{frame}");
        }
    }
}
