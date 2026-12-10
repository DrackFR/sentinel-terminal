#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Contract test for `fed_press` manifest, policy and registry wiring (SPEC-0032 N2).

#[path = "news_support.rs"]
mod support;

use std::sync::Arc;

use sentinel_core::{AssetClass, Protocol, ProviderId, RateLimitKind};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::news::sources::fed_press::FedPress;
use sentinel_providers::news::{fetch_poll, ingest_poll, register_news_providers, NewsState};
use sentinel_providers::policy::{policy, AiExposure, ExportClass, FetchMode};
use sentinel_providers::ProviderRegistry;
use support::{clock, news_fixture, NoResolver, T0};

#[tokio::test(start_paused = true)]
async fn fed_press_manifest_policy_and_gateway_contract() {
    let mut reg = ProviderRegistry::new();
    register_news_providers(&mut reg).unwrap();
    let id = ProviderId::new("fed_press").unwrap();
    let manifest = reg.manifest(&id).unwrap();
    assert_eq!(manifest.region, "US");
    assert_eq!(manifest.asset_classes, [AssetClass::Mac]);
    assert_eq!(manifest.protocols, [Protocol::Rest]);
    assert!(!manifest.pit_vintages && !manifest.byok_required);
    assert!(!manifest.commercial_redistribution_allowed);
    assert_eq!(manifest.rate_limit.kind, RateLimitKind::SequentialBurstOne);
    assert_eq!(
        (
            manifest.rate_limit.requests,
            manifest.rate_limit.per_seconds,
            manifest.rate_limit.burst
        ),
        (1, 300, Some(1))
    );

    let row = policy().unwrap().row("fed_press").unwrap();
    assert_eq!(row.fetch_mode, FetchMode::Automatic);
    assert_eq!(row.ai_exposure, AiExposure::Never);
    assert_eq!(row.export_class, ExportClass::AttributionRequired);
    assert!(row.default_enabled && row.implemented);

    let transport = ScriptedTransport::new();
    transport.push(RawResponse::ok(news_fixture("fed_press/success.xml")));
    let gw = reg.gateway(&id, Arc::new(transport.clone())).unwrap();
    let fetched = fetch_poll(&FedPress, &gw, &clock(T0)).await;
    let mut state = NewsState::default();
    let (frame, stats) = ingest_poll(&FedPress, fetched, &NoResolver, &mut state).unwrap();
    assert!(!frame.items.is_empty());
    assert_eq!(stats.new, frame.items.len() as u32);
    assert_eq!(transport.requests().len(), 1);
}
