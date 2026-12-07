//! Shared offline test helpers (no network, no clock, no randomness).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::{
    CoreError, EntityNode, EntityResolver, Figi, InstrumentNode, Lei, ProviderId,
    VendorTickerMapping,
};
use sentinel_providers::http::{HttpGateway, ScriptedTransport};
use sentinel_providers::RateLimiter;

pub const FIGI_PETR4: &str = "BBG000B9XRY4";
pub const FIGI_VALE3: &str = "BBG000BLNNH6";
pub const FIGI_OLDLOT3: &str = "BBG0000OLD13";

/// Deterministic in-test resolver stub (production code never invents FIGIs).
#[derive(Default)]
pub struct StubResolver {
    trusted: HashMap<(String, String), Figi>,
    pending: HashMap<(String, String), Figi>,
}

impl StubResolver {
    pub fn with(mut self, provider: &str, symbol: &str, figi: &str) -> Self {
        self.trusted
            .insert((provider.into(), symbol.into()), Figi::parse(figi).unwrap());
        self
    }

    pub fn with_pending(mut self, provider: &str, symbol: &str, figi: &str) -> Self {
        self.pending
            .insert((provider.into(), symbol.into()), Figi::parse(figi).unwrap());
        self
    }
}

impl EntityResolver for StubResolver {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        let key = (provider.as_str().to_owned(), vendor_symbol.to_owned());
        if let Some(f) = self.trusted.get(&key) {
            return Ok(Some(VendorTickerMapping::deterministic(
                provider.clone(),
                vendor_symbol,
                f.clone(),
            )));
        }
        Ok(self.pending.get(&key).map(|f| {
            VendorTickerMapping::fuzzy_candidate(provider.clone(), vendor_symbol, f.clone(), 0.5)
        }))
    }

    fn instrument(&self, _figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

pub fn ts(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

pub fn date(y: i16, m: i8, d: i8) -> jiff::civil::Date {
    jiff::civil::date(y, m, d)
}

/// Gateway over a scripted transport with a permissive limiter.
pub fn gateway(t: &ScriptedTransport) -> Arc<HttpGateway> {
    Arc::new(HttpGateway::with_transport(
        Arc::new(t.clone()),
        RateLimiter::token_bucket(1000, 1000.0).unwrap(),
    ))
}
