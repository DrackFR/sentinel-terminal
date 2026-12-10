#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §7 [N2]: news manifests, policy rows and `register_news_providers`.

use std::path::Path;

use sentinel_core::{AssetClass, Protocol, ProviderId, RateLimitKind};
use sentinel_providers::manifest::load_manifest;
use sentinel_providers::news::{register_news_providers, NEWS_BUNDLED};
use sentinel_providers::policy::{policy, AiExposure, ExportClass, FetchMode, TosClass};
use sentinel_providers::ProviderRegistry;

const OFFICIAL_IDS: [&str; 5] = [
    "fed_press",
    "ecb_press",
    "bcb_press",
    "ibge_news",
    "sec_press",
];

const BYOK_IDS: [&str; 2] = ["finnhub_news", "eodhd_news"];

#[test]
fn register_news_providers_registers_five_official_manifests_without_changing_bundled() {
    let bundled = ProviderRegistry::bundled().unwrap();
    assert_eq!(bundled.len(), 5);
    for id in OFFICIAL_IDS {
        let pid = ProviderId::new(id).unwrap();
        assert!(bundled.manifest(&pid).is_none(), "{id} must not be bundled");
    }

    let mut reg = ProviderRegistry::new();
    register_news_providers(&mut reg).unwrap();
    assert_eq!(reg.len(), 5);
    let ids: Vec<&str> = reg.manifests().map(|m| m.id.as_str()).collect();
    let mut expected = OFFICIAL_IDS.to_vec();
    expected.sort_unstable();
    assert_eq!(ids, expected);

    // Duplicate registration fails cleanly.
    assert!(register_news_providers(&mut reg).is_err());

    // No manifest on disk for descriptor-only BYOK news sources.
    let sources_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/news/sources");
    for id in BYOK_IDS {
        assert!(
            !sources_root.join(id).join("provider.toml").exists(),
            "{id} must have no provider.toml"
        );
    }

    // Embedded manifests match disk and SPEC-0032 §4.9.1 / §4.13.2.
    for (id, src) in NEWS_BUNDLED {
        let disk = load_manifest(&sources_root.join(id).join("provider.toml")).unwrap();
        let pid = ProviderId::new(id).unwrap();
        let registered = reg.manifest(&pid).unwrap();
        assert_eq!(registered, &disk, "{id}");
        assert!(!src.is_empty());
        assert!(!disk.commercial_redistribution_allowed, "{id}");
        assert!(!disk.pit_vintages && !disk.byok_required, "{id}");
        assert_eq!(disk.protocols, [Protocol::Rest], "{id}");
        assert_eq!(
            disk.contract_tests,
            [format!("tests/news_{id}_contract.rs")],
            "{id}"
        );
        match id {
            "fed_press" => {
                assert_eq!(disk.region, "US");
                assert_eq!(disk.asset_classes, [AssetClass::Mac]);
                assert_eq!(disk.rate_limit.kind, RateLimitKind::SequentialBurstOne);
                assert_eq!(
                    (
                        disk.rate_limit.requests,
                        disk.rate_limit.per_seconds,
                        disk.rate_limit.burst
                    ),
                    (1, 300, Some(1))
                );
            }
            "ecb_press" => {
                assert_eq!(disk.region, "EU");
                assert_eq!(disk.asset_classes, [AssetClass::Mac]);
                assert_eq!(disk.rate_limit.kind, RateLimitKind::SequentialBurstOne);
                assert_eq!(
                    (
                        disk.rate_limit.requests,
                        disk.rate_limit.per_seconds,
                        disk.rate_limit.burst
                    ),
                    (1, 300, Some(1))
                );
            }
            "bcb_press" => {
                assert_eq!(disk.region, "BR");
                assert_eq!(disk.asset_classes, [AssetClass::Mac]);
                assert_eq!(disk.rate_limit.kind, RateLimitKind::FixedWindow);
                assert_eq!(
                    (
                        disk.rate_limit.requests,
                        disk.rate_limit.per_seconds,
                        disk.rate_limit.burst
                    ),
                    (2, 300, Some(2))
                );
            }
            "ibge_news" => {
                assert_eq!(disk.region, "BR");
                assert_eq!(disk.asset_classes, [AssetClass::Mac]);
                assert_eq!(disk.rate_limit.kind, RateLimitKind::SequentialBurstOne);
                assert_eq!(
                    (
                        disk.rate_limit.requests,
                        disk.rate_limit.per_seconds,
                        disk.rate_limit.burst
                    ),
                    (1, 300, Some(1))
                );
            }
            "sec_press" => {
                assert_eq!(disk.region, "US");
                assert_eq!(disk.asset_classes, [AssetClass::Eq]);
                assert_eq!(disk.rate_limit.kind, RateLimitKind::SequentialBurstOne);
                assert_eq!(
                    (
                        disk.rate_limit.requests,
                        disk.rate_limit.per_seconds,
                        disk.rate_limit.burst
                    ),
                    (1, 300, Some(1))
                );
            }
            other => panic!("unexpected news manifest `{other}`"),
        }
    }
}

#[test]
fn news_policy_rows_satisfy_spec_0032_n2() {
    let pf = policy().unwrap();

    for id in OFFICIAL_IDS.iter().chain(&BYOK_IDS) {
        let row = pf.row(id).unwrap_or_else(|| panic!("missing row `{id}`"));
        assert_eq!(row.ai_exposure, AiExposure::Never, "{id}");
        assert_eq!(row.fixtures.as_deref(), Some("news"), "{id}");
        assert!(row.canary.is_none() && row.canary_gap.is_some(), "{id}");
        if *id == "fed_press" {
            assert_eq!(row.fetch_mode, FetchMode::Automatic);
            assert!(row.default_enabled);
        } else {
            assert_eq!(row.fetch_mode, FetchMode::OptInDownload, "{id}");
            assert!(!row.default_enabled, "{id}");
        }
    }

    for id in OFFICIAL_IDS {
        let row = pf.row(id).unwrap();
        assert!(row.implemented, "{id}");
        assert_eq!(row.limits.len(), 1, "{id} should have 1 limit row");
    }
    for id in BYOK_IDS {
        let row = pf.row(id).unwrap();
        assert!(!row.implemented, "{id}");
        assert!(row.limits.is_empty(), "{id} must have no limits rows");
        assert_eq!(row.tos_class, TosClass::ByokVendor, "{id}");
        assert_eq!(row.export_class, ExportClass::PersonalUse, "{id}");
        assert_eq!(row.unverified, ["ai_exposure"], "{id}");
    }

    for id in ["fed_press", "ecb_press", "sec_press"] {
        let row = pf.row(id).unwrap();
        assert!(row.unverified.is_empty(), "{id}");
        assert_eq!(
            row.verified_at.map(|d| d.to_string()).as_deref(),
            Some("2026-12-07"),
            "{id}"
        );
    }
    for id in ["bcb_press", "ibge_news"] {
        let row = pf.row(id).unwrap();
        assert!(
            row.unverified.iter().any(|f| f == "terms_url"),
            "{id} must list terms_url in unverified"
        );
    }
    let sec = pf.row("sec_press").unwrap();
    assert_eq!(sec.licence, "LicenseRef-SEC-fair-access");
}
