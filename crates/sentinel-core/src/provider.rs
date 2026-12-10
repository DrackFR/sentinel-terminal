//! TET (Transform-Extract-Transform) `DataProvider` trait and the `provider.toml`
//! manifest schema.
//!
//! Example manifest:
//!
//! ```toml
//! id = "fred"
//! region = "US"
//! asset_classes = ["MAC"]
//! protocols = ["rest"]
//! pit_vintages = true
//! byok_required = true
//! commercial_redistribution_allowed = false
//! contract_tests = ["tests/contract/fred.rs"]
//!
//! [rate_limit]
//! kind = "token_bucket"
//! requests = 120
//! per_seconds = 60
//! burst = 10
//! ```

use std::fmt;
use std::future::Future;
use std::str::FromStr;

use jiff::civil::Date;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::bitemporal::MacroObservation;
use crate::corporate_actions::CorporateActionEvent;
use crate::datahub::{AnalyticalBatch, AssetClass, DataHubTopic, QuoteSnapshot};
use crate::entity::{EntityResolver, Figi};
use crate::error::CoreError;
use crate::ohlcv::RawOhlcvBar;

/// Stable provider key (`[a-z0-9_-]`, 1-64 chars).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProviderId(String);

impl ProviderId {
    /// Validates a provider key.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        let ok = !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !ok {
            return Err(CoreError::identifier(
                "ProviderId",
                "must be 1-64 chars of [a-z0-9_-]",
            ));
        }
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ProviderId {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for ProviderId {
    type Error = CoreError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ProviderId> for String {
    fn from(id: ProviderId) -> Self {
        id.0
    }
}

/// Wire protocol a provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Rest,
    Ws,
    Sdmx,
    Xbrl,
    Dbn,
    PositionalFile,
}

/// Rate-limiting strategy declared by a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitKind {
    FixedWindow,
    TokenBucket,
    SequentialBurstOne,
    LatencyAdaptive,
}

/// Rate-limit parameters (`requests` per `per_seconds`, optional `burst`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimit {
    pub kind: RateLimitKind,
    pub requests: u32,
    pub per_seconds: u32,
    #[serde(default)]
    pub burst: Option<u32>,
}

/// Terms-of-service / distribution class of a provider manifest (owner decision 2026-12-09).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseClass {
    /// Standard official, open-data or BYOK provider.
    #[default]
    Standard,
    /// Unofficial / personal-use-only source (e.g. Yahoo Finance, audit P-65):
    /// off by default behind a single setting, clearly labelled in UI, never in distributed builds.
    PersonalUse,
}

/// Canonical opt-in setting key controlling all `personal_use` providers as one switch.
pub const PERSONAL_USE_ENTITLEMENT_ID: &str = "personal_use";

/// Provider ids belonging to [`UseClass::PersonalUse`]. Kept in `sentinel-core` so UI and
/// storage layers can label personal-use provenance without importing `sentinel-providers` (S1).
/// Enforced against all `provider.toml` manifests by `sentinel-providers`'s `policy_gate` test.
pub const PERSONAL_USE_PROVIDERS: &[&str] = &["nasdaq", "tradingview", "yahoo", "youtube"];

/// Arrow schema-metadata key the desktop sets on an analytical stream whose rows came,
/// at least in part, from a `personal_use` source (value [`PERSONAL_USE_METADATA_VALUE`]),
/// so every widget can label that data (Rule D5).
pub const USE_CLASS_METADATA_KEY: &str = "sentinel.use_class";

/// The [`USE_CLASS_METADATA_KEY`] value of personal-use data.
pub const PERSONAL_USE_METADATA_VALUE: &str = "personal_use";

/// Returns `true` when `provider_id` is a `personal_use` source.
#[must_use]
pub fn is_personal_use_provider_id(provider_id: &str) -> bool {
    PERSONAL_USE_PROVIDERS.contains(&provider_id)
}

/// Parsed `provider.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderManifest {
    pub id: ProviderId,
    pub region: String,
    pub asset_classes: Vec<AssetClass>,
    pub protocols: Vec<Protocol>,
    pub pit_vintages: bool,
    pub byok_required: bool,
    pub commercial_redistribution_allowed: bool,
    #[serde(default)]
    pub use_class: UseClass,
    pub rate_limit: RateLimit,
    pub contract_tests: Vec<String>,
}

impl ProviderManifest {
    /// Parses and validates a `provider.toml` document.
    pub fn from_toml_str(input: &str) -> Result<Self, CoreError> {
        let manifest: Self =
            toml::from_str(input).map_err(|e| CoreError::InvalidManifest(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Checks cross-field invariants.
    pub fn validate(&self) -> Result<(), CoreError> {
        let bad = |msg: &str| Err(CoreError::InvalidManifest(msg.to_owned()));
        if self.region.is_empty()
            || !self
                .region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return bad("region must be a non-empty [A-Za-z0-9-] code");
        }
        if self.asset_classes.is_empty() {
            return bad("asset_classes must not be empty");
        }
        if self.protocols.is_empty() {
            return bad("protocols must not be empty");
        }
        if self.rate_limit.requests == 0 || self.rate_limit.per_seconds == 0 {
            return bad("rate_limit.requests and rate_limit.per_seconds must be positive");
        }
        if self.rate_limit.burst == Some(0) {
            return bad("rate_limit.burst must be positive when set");
        }
        if self.contract_tests.iter().any(|t| t.trim().is_empty()) {
            return bad("contract_tests entries must not be empty");
        }
        if self.use_class == UseClass::PersonalUse && self.commercial_redistribution_allowed {
            return bad("personal_use providers cannot allow commercial redistribution");
        }
        Ok(())
    }
}

/// Provider-agnostic data request (D1: canonical identifiers only).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderRequest {
    pub topic: DataHubTopic,
    /// Mandatory knowledge cutoff (no silent look-ahead).
    pub as_of_date: Timestamp,
    pub start: Option<Date>,
    pub end: Option<Date>,
}

/// Canonical output of a provider's final transform step.
#[derive(Debug, Clone)]
pub enum ProviderOutput {
    MacroObservations(Vec<MacroObservation>),
    OhlcvBars {
        figi: Figi,
        bars: Vec<RawOhlcvBar>,
    },
    CorporateActions(Vec<CorporateActionEvent>),
    Quote(QuoteSnapshot),
    /// Large analytical tables travel as Arrow only (Rules S3, D4).
    Analytical(AnalyticalBatch),
}

/// TET provider contract: transform the canonical request into a vendor query,
/// extract the raw payload, transform it back into canonical data.
pub trait DataProvider {
    /// Vendor-native query representation.
    type VendorQuery: Send;
    /// Vendor-native raw payload.
    type RawPayload: Send;

    /// Static manifest (`provider.toml`).
    fn manifest(&self) -> &ProviderManifest;

    /// Canonical request to vendor query.
    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError>;

    /// Performs the (async) vendor call.
    fn extract_raw(
        &self,
        query: &Self::VendorQuery,
    ) -> impl Future<Output = Result<Self::RawPayload, CoreError>> + Send;

    /// Raw payload to canonical data; vendor symbols are resolved via `resolver`.
    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError>;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::entity::{EntityNode, InstrumentNode, Lei, VendorTickerMapping};
    use std::task::{Context, Poll, Waker};

    const MANIFEST: &str = r#"
id = "fred"
region = "US"
asset_classes = ["MAC"]
protocols = ["rest", "sdmx"]
pit_vintages = true
byok_required = true
commercial_redistribution_allowed = false
contract_tests = ["tests/contract/fred.rs"]

[rate_limit]
kind = "token_bucket"
requests = 120
per_seconds = 60
burst = 10
"#;

    #[test]
    fn manifest_parses_all_required_fields() {
        let m = ProviderManifest::from_toml_str(MANIFEST).unwrap();
        assert_eq!(m.id.as_str(), "fred");
        assert_eq!(m.asset_classes, vec![AssetClass::Mac]);
        assert_eq!(m.protocols, vec![Protocol::Rest, Protocol::Sdmx]);
        assert!(m.pit_vintages && m.byok_required && !m.commercial_redistribution_allowed);
        assert_eq!(m.rate_limit.kind, RateLimitKind::TokenBucket);
        assert_eq!(m.rate_limit.burst, Some(10));
    }

    #[test]
    fn manifest_rejects_missing_unknown_and_invalid() {
        assert!(
            ProviderManifest::from_toml_str(&MANIFEST.replace("pit_vintages = true\n", ""))
                .is_err()
        );
        assert!(ProviderManifest::from_toml_str(&format!("{MANIFEST}\nextra = 1")).is_err());
        assert!(ProviderManifest::from_toml_str(
            &MANIFEST.replace("id = \"fred\"", "id = \"FRED!\"")
        )
        .is_err());
        assert!(ProviderManifest::from_toml_str(&MANIFEST.replace("[\"MAC\"]", "[]")).is_err());
        assert!(
            ProviderManifest::from_toml_str(&MANIFEST.replace("[\"MAC\"]", "[\"XXX\"]")).is_err()
        );
        assert!(ProviderManifest::from_toml_str(
            &MANIFEST.replace("requests = 120", "requests = 0")
        )
        .is_err());
        assert!(
            ProviderManifest::from_toml_str(&MANIFEST.replace("token_bucket", "leaky")).is_err()
        );
        assert!(ProviderManifest::from_toml_str("garbage = ").is_err());
    }

    #[test]
    fn provider_id_validation() {
        assert!(ProviderId::new("bcb-sgs_1").is_ok());
        assert!(ProviderId::new("").is_err());
        assert!(ProviderId::new("Has Space").is_err());
    }

    #[test]
    fn manifest_use_class_defaults_and_rejects_commercial_personal_use() {
        let std_m = ProviderManifest::from_toml_str(MANIFEST).unwrap();
        assert_eq!(std_m.use_class, UseClass::Standard);

        let personal = format!("use_class = \"personal_use\"\n{MANIFEST}");
        let m = ProviderManifest::from_toml_str(&personal).unwrap();
        assert_eq!(m.use_class, UseClass::PersonalUse);

        let illegal = personal.replace(
            "commercial_redistribution_allowed = false",
            "commercial_redistribution_allowed = true",
        );
        assert!(ProviderManifest::from_toml_str(&illegal).is_err());
        assert!(is_personal_use_provider_id("yahoo"));
        assert!(!is_personal_use_provider_id("brapi"));
    }

    struct NoopResolver;
    impl EntityResolver for NoopResolver {
        fn resolve_vendor_ticker(
            &self,
            _: &ProviderId,
            _: &str,
        ) -> Result<Option<VendorTickerMapping>, CoreError> {
            Ok(None)
        }
        fn instrument(&self, _: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
            Ok(None)
        }
        fn entity_by_lei(&self, _: &Lei) -> Result<Option<EntityNode>, CoreError> {
            Ok(None)
        }
    }

    struct FakeProvider(ProviderManifest);
    impl DataProvider for FakeProvider {
        type VendorQuery = String;
        type RawPayload = Vec<f64>;
        fn manifest(&self) -> &ProviderManifest {
            &self.0
        }
        fn transform_query(&self, req: &ProviderRequest) -> Result<String, CoreError> {
            Ok(req.topic.to_string())
        }
        async fn extract_raw(&self, query: &String) -> Result<Vec<f64>, CoreError> {
            Ok(vec![query.len() as f64])
        }
        fn transform_data(
            &self,
            raw: Vec<f64>,
            _: &dyn EntityResolver,
        ) -> Result<ProviderOutput, CoreError> {
            Ok(ProviderOutput::OhlcvBars {
                figi: Figi::parse("BBG000B9XRY4")?,
                bars: raw
                    .into_iter()
                    .map(|v| RawOhlcvBar {
                        timestamp_ns: 0,
                        open: v,
                        high: v,
                        low: v,
                        close: v,
                        volume: 0.0,
                    })
                    .collect(),
            })
        }
    }

    fn block_on<F: Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    #[test]
    fn tet_pipeline_round_trips_through_trait() {
        let provider = FakeProvider(ProviderManifest::from_toml_str(MANIFEST).unwrap());
        let req = ProviderRequest {
            topic: DataHubTopic::MacroPit(
                crate::bitemporal::SeriesId::new("FRED:CPIAUCSL").unwrap(),
            ),
            as_of_date: Timestamp::UNIX_EPOCH,
            start: None,
            end: None,
        };
        let q = provider.transform_query(&req).unwrap();
        assert_eq!(q, "macro:pit:FRED:CPIAUCSL");
        let raw = block_on(provider.extract_raw(&q)).unwrap();
        match provider.transform_data(raw, &NoopResolver).unwrap() {
            ProviderOutput::OhlcvBars { bars, .. } => assert_eq!(bars.len(), 1),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(provider.manifest().id.as_str(), "fred");
    }
}
