#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Contract test for `sec_press` manifest, policy and opt-in gate (SPEC-0032 N2).

use std::sync::Arc;

use sentinel_core::{AssetClass, Protocol, ProviderId, RateLimitKind};
use sentinel_providers::http::{GatewayRequest, RawResponse, ScriptedTransport};
use sentinel_providers::news::register_news_providers;
use sentinel_providers::policy::{policy, AiExposure, ExportClass, FetchMode};
use sentinel_providers::{OptInGrant, ProviderError, ProviderRegistry};

#[tokio::test(start_paused = true)]
async fn sec_press_manifest_policy_and_optin_gate_contract() {
    let mut reg = ProviderRegistry::new();
    register_news_providers(&mut reg).unwrap();
    let id = ProviderId::new("sec_press").unwrap();
    let manifest = reg.manifest(&id).unwrap();
    assert_eq!(manifest.region, "US");
    assert_eq!(manifest.asset_classes, [AssetClass::Eq]);
    assert_eq!(manifest.protocols, [Protocol::Rest]);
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

    let row = policy().unwrap().row("sec_press").unwrap();
    assert_eq!(row.fetch_mode, FetchMode::OptInDownload);
    assert_eq!(row.ai_exposure, AiExposure::Never);
    assert_eq!(row.export_class, ExportClass::AttributionRequired);
    assert_eq!(row.licence, "LicenseRef-SEC-fair-access");
    assert!(!row.default_enabled && row.implemented);

    let transport = ScriptedTransport::new();
    transport.push(RawResponse::ok(b"<rss/>".to_vec()));
    let gw = reg.gateway(&id, Arc::new(transport.clone())).unwrap();
    let req = GatewayRequest::new("sec_press", "https://www.sec.gov/news/pressreleases.rss")
        .unwrap()
        .with_user_agent("SentinelTerminal ops@sentinel-terminal.dev")
        .unwrap();
    assert!(matches!(
        gw.get(&req).await.unwrap_err(),
        ProviderError::OptInRequired { .. }
    ));
    assert!(transport.requests().is_empty());

    reg.grant_opt_in(OptInGrant {
        provider: id,
        granted_at: "2026-12-10T12:00:00Z".parse().unwrap(),
    });
    assert!(gw.get(&req).await.is_ok());
}
