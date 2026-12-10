//! Real-time streaming providers and the local microstructure recorder (SPEC-0007).
//!
//! Plugged in by SPEC-0004's `build.rs` hook (`cfg(sentinel_has_stream)`), with zero
//! edits to `Cargo.toml` or `lib.rs`. Every connector:
//!
//! - parses frames with `sonic-rs` into borrowed structs;
//! - routes REST discovery and resync through [`crate::HttpGateway::get`] and a
//!   [`crate::RateLimiter`];
//! - resolves venue identifiers once, at subscribe time, into core
//!   [`sentinel_core::InstrumentKey`]s (Rule D1);
//! - publishes through a generic `P: sentinel_core::DataHubPublisher` (Rule D2), with an
//!   explicit [`sentinel_core::FreshnessBadge`] on every envelope (Rule D5).
//!
//! Ingestion is strictly read-only: no order submission and no signed write calls.

pub mod book;
pub mod error;
pub mod finnhub;
pub mod kalshi;
#[cfg(test)]
mod perf;
pub mod perps;
pub mod polymarket;
pub mod prediction_rest;
pub mod recorder;
pub mod ws_supervisor;

pub use error::StreamError;

use sentinel_core::ProviderManifest;

use crate::error::ProviderError;
use crate::manifest::parse_manifest;
use crate::registry::ProviderRegistry;

/// `polymarket` manifest source.
pub const POLYMARKET_TOML: &str = include_str!("polymarket/provider.toml");
/// `kalshi` manifest source.
pub const KALSHI_TOML: &str = include_str!("kalshi/provider.toml");
/// `binance` (USD-M perpetuals) manifest source.
pub const BINANCE_TOML: &str = include_str!("perps/binance/provider.toml");
/// `hyperliquid` (perpetuals) manifest source.
pub const HYPERLIQUID_TOML: &str = include_str!("perps/hyperliquid/provider.toml");
/// `finnhub` (free WebSocket, BYOK, non-commercial) manifest source.
pub const FINNHUB_TOML: &str = include_str!("finnhub/provider.toml");

/// All streaming `(provider id, manifest source)` pairs. `manifest::BUNDLED` is not
/// edited: the composition root calls both `ProviderRegistry::bundled()` and
/// [`register_stream_providers`].
pub const STREAM_BUNDLED: [(&str, &str); 5] = [
    ("polymarket", POLYMARKET_TOML),
    ("kalshi", KALSHI_TOML),
    ("binance", BINANCE_TOML),
    ("hyperliquid", HYPERLIQUID_TOML),
    ("finnhub", FINNHUB_TOML),
];

/// Parses every streaming manifest.
pub fn stream_manifests() -> Result<Vec<ProviderManifest>, ProviderError> {
    STREAM_BUNDLED
        .iter()
        .map(|(_, src)| parse_manifest(src))
        .collect()
}

/// Registers the five streaming manifests through [`ProviderRegistry::register`].
pub fn register_stream_providers(registry: &mut ProviderRegistry) -> Result<(), ProviderError> {
    for manifest in stream_manifests()? {
        registry.register(manifest)?;
    }
    Ok(())
}

/// Test-only DataHub publisher that captures every envelope and validates it.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{Arc, Mutex, PoisonError};

    use sentinel_core::{CoreError, DataHubPublisher, MarketTickEnvelope};

    type Rejected = Vec<(MarketTickEnvelope, CoreError)>;

    /// Captures envelopes in a `std::sync::Mutex` that is never held across `.await`.
    /// Every envelope must pass [`MarketTickEnvelope::validate`]; invalid ones are kept
    /// apart so tests can assert there are none.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct CapturingPublisher {
        seen: Arc<Mutex<Vec<MarketTickEnvelope>>>,
        invalid: Arc<Mutex<Rejected>>,
    }

    impl CapturingPublisher {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        /// Every valid envelope so far. Panics (test-only) if any envelope was invalid.
        pub(crate) fn envelopes(&self) -> Vec<MarketTickEnvelope> {
            let invalid = self.invalid.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(
                invalid.is_empty(),
                "invalid envelopes published: {invalid:?}"
            );
            drop(invalid);
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        pub(crate) fn len(&self) -> usize {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len()
        }
    }

    thread_local! {
        static LOG_SINK: std::cell::RefCell<Option<Arc<Mutex<Vec<u8>>>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Clears this thread's log sink on drop.
    pub(crate) struct LogGuard;

    impl Drop for LogGuard {
        fn drop(&mut self) {
            LOG_SINK.with(|s| s.borrow_mut().take());
        }
    }

    /// Captures every `tracing` event (all levels) emitted on this thread. A single global
    /// TRACE subscriber routes events to the calling thread's buffer, so callsite interest
    /// caching can never hide an event from a capture.
    pub(crate) fn capture_logs() -> (LogGuard, Arc<Mutex<Vec<u8>>>) {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(|| LogWriter)
                .finish();
            let _ = tracing::subscriber::set_global_default(subscriber);
        });
        let buf: Arc<Mutex<Vec<u8>>> = Arc::default();
        LOG_SINK.with(|s| *s.borrow_mut() = Some(Arc::clone(&buf)));
        (LogGuard, buf)
    }

    /// Captured log text.
    pub(crate) fn logged(buf: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8_lossy(&buf.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }

    struct LogWriter;

    impl std::io::Write for LogWriter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            LOG_SINK.with(|s| {
                if let Some(buf) = s.borrow().as_ref() {
                    buf.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(data);
                }
            });
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl DataHubPublisher for CapturingPublisher {
        fn publish(
            &self,
            envelope: MarketTickEnvelope,
        ) -> impl std::future::Future<Output = Result<(), CoreError>> + Send {
            let result = match envelope.validate() {
                Ok(()) => {
                    self.seen
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(envelope);
                    Ok(())
                }
                Err(err) => {
                    self.invalid
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((envelope, err.clone()));
                    Err(err)
                }
            };
            std::future::ready(result)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::path::Path;

    use sentinel_core::{AssetClass, Protocol, ProviderId, RateLimitKind};

    use super::*;
    use crate::manifest::load_manifest;

    #[test]
    fn five_stream_manifests_parse_and_register() {
        let all = stream_manifests().unwrap();
        let ids: Vec<&str> = all.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            ["polymarket", "kalshi", "binance", "hyperliquid", "finnhub"]
        );
        for (id, src) in STREAM_BUNDLED {
            let m = ProviderManifest::from_toml_str(src).unwrap();
            assert_eq!(m.id.as_str(), id);
        }
        let mut reg = ProviderRegistry::bundled().unwrap();
        register_stream_providers(&mut reg).unwrap();
        assert_eq!(reg.len(), 10);
        assert_eq!(reg.by_asset_class(AssetClass::Pm).count(), 2);
        assert_eq!(reg.by_asset_class(AssetClass::Perp).count(), 2);
        // Registering twice is rejected (duplicate ids).
        assert!(register_stream_providers(&mut reg).is_err());
    }

    #[test]
    fn manifest_files_on_disk_match_the_bundle() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/stream");
        let dirs = [
            "polymarket",
            "kalshi",
            "perps/binance",
            "perps/hyperliquid",
            "finnhub",
        ];
        for ((_, src), dir) in STREAM_BUNDLED.iter().zip(dirs) {
            let on_disk = load_manifest(&root.join(dir).join("provider.toml")).unwrap();
            assert_eq!(on_disk, parse_manifest(src).unwrap());
            // Every declared contract test exists in the crate.
            for path in &on_disk.contract_tests {
                let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
                assert!(file.is_file(), "missing contract test {}", file.display());
            }
        }
    }

    #[tokio::test]
    async fn capturing_publisher_keeps_valid_envelopes_and_flags_invalid_ones() {
        use sentinel_core::{
            DataHubPublisher, DataHubTopic, FreshnessBadge, InstrumentKey, MarketTickEnvelope,
            MarketTickPayload, TradeSide, TradeTick,
        };
        let publisher = test_support::CapturingPublisher::new();
        let key: sentinel_core::VenueInstrumentKey = "kalshi:KXFED-25DEC-T4.25".parse().unwrap();
        let trade = |price: f64| MarketTickEnvelope {
            topic: DataHubTopic::PredictionTrade(key.clone()),
            sequence: 1,
            received_at_ns: 1,
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("kalshi").unwrap(),
            payload: MarketTickPayload::Trade(TradeTick {
                instrument: InstrumentKey::Venue(key.clone()),
                timestamp_ns: 1,
                price,
                size: 1.0,
                aggressor: TradeSide::Buy,
                is_liquidation: false,
                trade_id: None,
            }),
        };
        publisher.publish(trade(0.42)).await.unwrap();
        assert_eq!(publisher.len(), 1);
        assert_eq!(publisher.envelopes().len(), 1);
        // A probability above 1.0 is rejected by `MarketTickEnvelope::validate`.
        assert!(publisher.publish(trade(1.5)).await.is_err());
        assert!(std::panic::catch_unwind(|| publisher.envelopes()).is_err());
    }

    #[test]
    fn declared_flags_follow_the_spec() {
        let by = |id: &str| {
            stream_manifests()
                .unwrap()
                .into_iter()
                .find(|m| m.id == ProviderId::new(id).unwrap())
                .unwrap()
        };
        let pm = by("polymarket");
        assert_eq!(pm.asset_classes, [AssetClass::Pm]);
        assert_eq!(pm.protocols, [Protocol::Rest, Protocol::Ws]);
        assert_eq!(pm.rate_limit.kind, RateLimitKind::LatencyAdaptive);
        assert_eq!(
            (pm.rate_limit.requests, pm.rate_limit.per_seconds),
            (1500, 10)
        );
        assert!(!pm.byok_required && pm.commercial_redistribution_allowed);

        let kalshi = by("kalshi");
        assert_eq!(kalshi.region, "US");
        assert_eq!(kalshi.asset_classes, [AssetClass::Pm]);
        assert!(kalshi.byok_required);
        assert_eq!(kalshi.rate_limit.kind, RateLimitKind::TokenBucket);
        assert_eq!(kalshi.rate_limit.burst, Some(200));

        for id in ["binance", "hyperliquid"] {
            let m = by(id);
            assert_eq!(m.asset_classes, [AssetClass::Perp]);
            assert_eq!(m.rate_limit.kind, RateLimitKind::FixedWindow);
            assert!(!m.byok_required && !m.pit_vintages);
        }
        assert_eq!(by("binance").protocols, [Protocol::Rest, Protocol::Ws]);
        assert_eq!(by("hyperliquid").protocols, [Protocol::Rest, Protocol::Ws]);
        assert_eq!(by("binance").rate_limit.requests, 2400);
        assert_eq!(by("hyperliquid").rate_limit.requests, 1200);

        let finnhub = by("finnhub");
        assert_eq!(finnhub.asset_classes, [AssetClass::Eq]);
        assert!(finnhub.byok_required);
        assert!(!finnhub.commercial_redistribution_allowed);
        assert_eq!(finnhub.rate_limit.burst, Some(30));
    }
}
