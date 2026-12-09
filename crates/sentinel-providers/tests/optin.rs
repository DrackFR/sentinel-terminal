//! SPEC-0028 §4.3.5 opt-in gate: the fetch mode is checked before any transport call.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use sentinel_core::{Figi, ProviderId, ProviderManifest};
use sentinel_providers::http::{GatewayRequest, RawResponse, ScriptedTransport};
use sentinel_providers::official::b3_cotahist::{
    B3Cotahist, CotahistConfig, CotahistFile, CotahistQuery,
};
use sentinel_providers::policy::FetchGate;
use sentinel_providers::{FetchMode, OptInGrant, ProviderError, ProviderRegistry};

fn cotahist_id() -> ProviderId {
    ProviderId::new("b3_cotahist").unwrap()
}

fn query() -> CotahistQuery {
    CotahistQuery {
        file: CotahistFile::Annual(2024),
        figi: Figi::parse("BBG000B9XRY4").unwrap(),
        start: None,
        end: None,
        as_of: "2025-01-02T00:00:00Z".parse().unwrap(),
    }
}

/// The COTAHIST connector over a registry gateway, with the automated-download flag
/// set (so the only thing between it and the network is the policy gate).
fn cotahist(reg: &ProviderRegistry, t: &ScriptedTransport) -> B3Cotahist {
    let gw = reg.gateway(&cotahist_id(), Arc::new(t.clone())).unwrap();
    B3Cotahist::with_config(
        Arc::new(gw),
        CotahistConfig {
            allow_automated_download: true,
            base_url: "https://archive.test/".to_owned(),
        },
    )
    .unwrap()
}

async fn fetch(reg: &ProviderRegistry, t: &ScriptedTransport) -> Result<Vec<u8>, ProviderError> {
    let reg_gw = reg.gateway(&cotahist_id(), Arc::new(t.clone())).unwrap();
    let request = cotahist(reg, t)
        .download_request(&query())
        .unwrap()
        .unwrap();
    reg_gw.get(&request).await.map(|r| r.body)
}

#[tokio::test(start_paused = true)]
async fn optin_cotahist_refused_without_grant() {
    let reg = ProviderRegistry::bundled().unwrap();
    assert_eq!(
        reg.fetch_mode(&cotahist_id()),
        Some(FetchMode::OptInDownload)
    );
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("never reached"));
    let err = fetch(&reg, &t).await.unwrap_err();
    assert!(
        matches!(
            &err,
            ProviderError::OptInRequired { provider, fetch_mode: FetchMode::OptInDownload }
                if provider.as_str() == "b3_cotahist"
        ),
        "{err:?}"
    );
    assert!(t.requests().is_empty(), "0 transport calls");
}

#[tokio::test(start_paused = true)]
async fn optin_cotahist_allowed_with_grant() {
    let reg = ProviderRegistry::bundled().unwrap();
    reg.grant_opt_in(OptInGrant {
        provider: cotahist_id(),
        granted_at: "2026-12-08T12:00:00Z".parse().unwrap(),
    });
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("zip bytes"));
    assert_eq!(fetch(&reg, &t).await.unwrap(), b"zip bytes");
    assert_eq!(t.requests().len(), 1);
    // Revoking closes the gate again.
    reg.revoke_opt_in(&cotahist_id());
    t.push(RawResponse::ok("never reached"));
    let err = fetch(&reg, &t).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::OptInRequired { .. }),
        "{err:?}"
    );
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn optin_manual_import_always_refuses_network() {
    let id = ProviderId::new("manual_source").unwrap();
    let grants = Arc::default();
    let gate = FetchGate::new(id.clone(), FetchMode::ManualImport, Arc::clone(&grants));
    assert!(matches!(
        gate.check(),
        Err(ProviderError::OptInRequired { .. })
    ));
    // Even with a grant, a manual-import source never reaches the network.
    grants.write().unwrap().insert(
        id.clone(),
        OptInGrant {
            provider: id.clone(),
            granted_at: "2026-12-08T12:00:00Z".parse().unwrap(),
        },
    );
    assert!(matches!(
        gate.check(),
        Err(ProviderError::OptInRequired {
            fetch_mode: FetchMode::ManualImport,
            ..
        })
    ));
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("never reached"));
    let gw = sentinel_providers::HttpGateway::with_transport(
        Arc::new(t.clone()),
        sentinel_providers::RateLimiter::token_bucket(10, 10.0).unwrap(),
    )
    .with_fetch_gate(gate);
    let err = gw
        .get(&GatewayRequest::new("manual_source", "https://x.test/file").unwrap())
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProviderError::OptInRequired { .. }),
        "{err:?}"
    );
    assert!(t.requests().is_empty());
}

const FINRA_TOML: &str = r#"
id = "finra"
region = "US"
asset_classes = ["EQ"]
protocols = ["rest"]
pit_vintages = false
byok_required = false
commercial_redistribution_allowed = false
contract_tests = []

[rate_limit]
kind = "fixed_window"
requests = 1
per_seconds = 1
"#;

#[test]
fn optin_prohibited_registration_fails() {
    let mut reg = ProviderRegistry::new();
    let err = reg
        .register(ProviderManifest::from_toml_str(FINRA_TOML).unwrap())
        .unwrap_err();
    assert!(matches!(err, ProviderError::Policy(_)), "{err:?}");
    assert!(err.to_string().contains("finra"), "{err}");
    assert!(reg.fetch_mode(&ProviderId::new("finra").unwrap()).is_none());
}
