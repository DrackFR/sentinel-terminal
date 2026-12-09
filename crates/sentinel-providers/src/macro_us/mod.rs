//! US federal statistics providers (SPEC-0034): BLS, BEA, EIA, FiscalData and CFTC COT.
//!
//! Every connector implements `sentinel_core::DataProvider` for `macro:pit:<SERIES>`,
//! routes outbound HTTP through the shared [`crate::http::HttpGateway`], and attributes
//! `known_at` conservatively under Rule D3 via [`common::release::ReleaseSource`] and
//! [`common::fold::fold_us_capture`].

pub mod bea;
pub mod bls;
pub mod cftc;
pub mod common;
pub mod eia;
pub mod fiscal;

pub use common::ids::{format_series_id, parse_series_id, UsSeriesKey};
#[cfg(sentinel_has_macro_intl)]
pub use common::intl_adapter::register_us_prefixes;

use sentinel_core::ProviderManifest;

use crate::error::ProviderError;
use crate::manifest::parse_manifest;

/// The five bundled `macro_us` manifests, parsed and validated (`include_str!` of each
/// `provider.toml`, SPEC-0034 §4.1).
pub fn manifests() -> Result<Vec<ProviderManifest>, ProviderError> {
    [
        bls::PROVIDER_TOML,
        bea::PROVIDER_TOML,
        eia::PROVIDER_TOML,
        fiscal::PROVIDER_TOML,
        cftc::PROVIDER_TOML,
    ]
    .into_iter()
    .map(parse_manifest)
    .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use jiff::civil::date;
    use jiff::Timestamp;
    use sentinel_core::{
        AssetClass, DataHubTopic, DataProvider, Protocol, ProviderRequest, RateLimitKind, SeriesId,
    };
    use serde::Deserialize;
    use sonic_rs::JsonContainerTrait;
    use tracing_subscriber::fmt::MakeWriter;

    use super::*;
    use crate::http::{
        redact_url, Auth, HttpGateway, RawResponse, RetryPolicy, ScriptedTransport, SecretString,
    };
    use crate::macro_us::bea::Bea;
    use crate::macro_us::bls::Bls;
    use crate::macro_us::common::meta::UsDiagnostics;
    use crate::macro_us::common::release::NoReleases;
    use crate::macro_us::eia::{Eia, EiaConfig};
    use crate::official::clock::FixedClock;
    use crate::rate_limit::RateLimiter;

    #[test]
    fn manifests_parse_and_match_spec() {
        let all = manifests().unwrap();
        assert_eq!(all.len(), 5);
        let by = |id: &str| {
            all.iter()
                .find(|m| m.id.as_str() == id)
                .unwrap_or_else(|| panic!("missing manifest {id}"))
        };

        let bls_m = by("bls");
        assert_eq!(bls_m.region, "US");
        assert_eq!(bls_m.asset_classes, vec![AssetClass::Mac]);
        assert_eq!(bls_m.protocols, vec![Protocol::Rest]);
        assert!(
            bls_m.pit_vintages && !bls_m.byok_required && bls_m.commercial_redistribution_allowed
        );
        assert_eq!(bls_m.rate_limit.kind, RateLimitKind::FixedWindow);
        assert_eq!(
            (
                bls_m.rate_limit.requests,
                bls_m.rate_limit.per_seconds,
                bls_m.rate_limit.burst
            ),
            (50, 10, Some(1))
        );

        let bea_m = by("bea");
        assert_eq!(bea_m.region, "US");
        assert_eq!(bea_m.asset_classes, vec![AssetClass::Mac]);
        assert!(
            bea_m.pit_vintages && bea_m.byok_required && bea_m.commercial_redistribution_allowed
        );
        assert_eq!(bea_m.rate_limit.kind, RateLimitKind::FixedWindow);
        assert_eq!(
            (
                bea_m.rate_limit.requests,
                bea_m.rate_limit.per_seconds,
                bea_m.rate_limit.burst
            ),
            (60, 60, Some(1))
        );

        let eia_m = by("eia");
        assert_eq!(eia_m.region, "US");
        assert_eq!(eia_m.asset_classes, vec![AssetClass::Mac, AssetClass::Cmd]);
        assert!(
            eia_m.pit_vintages && eia_m.byok_required && eia_m.commercial_redistribution_allowed
        );
        assert_eq!(eia_m.rate_limit.kind, RateLimitKind::TokenBucket);
        assert_eq!(
            (
                eia_m.rate_limit.requests,
                eia_m.rate_limit.per_seconds,
                eia_m.rate_limit.burst
            ),
            (4, 1, Some(4))
        );

        let fiscal_m = by("fiscal_data");
        assert_eq!(fiscal_m.region, "US");
        assert_eq!(fiscal_m.asset_classes, vec![AssetClass::Mac]);
        assert!(
            fiscal_m.pit_vintages
                && !fiscal_m.byok_required
                && fiscal_m.commercial_redistribution_allowed
        );
        assert_eq!(fiscal_m.rate_limit.kind, RateLimitKind::FixedWindow);
        assert_eq!(
            (
                fiscal_m.rate_limit.requests,
                fiscal_m.rate_limit.per_seconds,
                fiscal_m.rate_limit.burst
            ),
            (2, 1, Some(1))
        );

        let cftc_m = by("cftc_cot");
        assert_eq!(cftc_m.region, "US");
        assert_eq!(cftc_m.asset_classes, vec![AssetClass::Fut, AssetClass::Cmd]);
        assert!(
            cftc_m.pit_vintages
                && !cftc_m.byok_required
                && cftc_m.commercial_redistribution_allowed
        );
        assert_eq!(cftc_m.rate_limit.kind, RateLimitKind::FixedWindow);
        assert_eq!(
            (
                cftc_m.rate_limit.requests,
                cftc_m.rate_limit.per_seconds,
                cftc_m.rate_limit.burst
            ),
            (1, 1, Some(1))
        );
    }

    #[derive(Deserialize)]
    struct ProvenanceDoc {
        fixtures: Vec<ProvenanceRow>,
    }

    #[derive(Deserialize)]
    struct ProvenanceRow {
        file: String,
        kind: String,
        shape_source: String,
        created: String,
    }

    fn walk_files(root: &Path, base: &Path, out: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk_files(&path, base, out);
            } else {
                let rel = path.strip_prefix(base).unwrap();
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if rel_str != "PROVENANCE.toml" {
                    out.insert(rel_str);
                }
            }
        }
    }

    #[test]
    fn fixtures_all_synthetic_and_listed() {
        let fixtures_dir: PathBuf =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/macro_us/fixtures");
        let prov_text = std::fs::read_to_string(fixtures_dir.join("PROVENANCE.toml")).unwrap();
        let doc: ProvenanceDoc = toml::from_str(&prov_text).unwrap();

        let mut on_disk = BTreeSet::new();
        walk_files(&fixtures_dir, &fixtures_dir, &mut on_disk);

        let mut listed = BTreeSet::new();
        for row in &doc.fixtures {
            assert_eq!(row.kind, "synthetic", "fixture {} not synthetic", row.file);
            assert!(
                row.shape_source.starts_with("https://"),
                "fixture {} shape_source must be official URL",
                row.file
            );
            assert!(
                !row.created.is_empty(),
                "fixture {} missing created date",
                row.file
            );
            assert!(
                listed.insert(row.file.clone()),
                "duplicate PROVENANCE.toml row for {}",
                row.file
            );
        }
        assert_eq!(listed, on_disk);
    }

    #[test]
    fn macro_us_static_size() {
        let manifests_bytes = bls::PROVIDER_TOML.len()
            + bea::PROVIDER_TOML.len()
            + eia::PROVIDER_TOML.len()
            + fiscal::PROVIDER_TOML.len()
            + cftc::PROVIDER_TOML.len();
        let bls_cat_bytes: usize = bls::catalog::BLS_CATALOG
            .iter()
            .map(|(k, p)| k.len() + p.0.len())
            .sum();
        let eia_cat_bytes: usize = eia::catalog::EIA_CATALOG
            .iter()
            .map(|(k, p)| k.len() + p.0.len())
            .sum();
        let cftc_cat_bytes: usize = cftc::catalog::LEGACY_CATEGORIES
            .iter()
            .chain(&cftc::catalog::DISAGG_CATEGORIES)
            .chain(&cftc::catalog::TFF_CATEGORIES)
            .map(|c| c.long.len() + c.short.len() + c.spread.map_or(0, str::len))
            .sum();
        let total = manifests_bytes + bls_cat_bytes + eia_cat_bytes + cftc_cat_bytes;
        assert!(
            total <= 32 * 1024,
            "embedded manifests and catalogues = {total} bytes > 32 KiB"
        );
    }

    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    struct GuardWriter(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for GuardWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for SharedBuf {
        type Writer = GuardWriter;
        fn make_writer(&'a self) -> Self::Writer {
            GuardWriter(Arc::clone(&self.0))
        }
    }

    fn fast_gateway(transport: Arc<ScriptedTransport>) -> Arc<HttpGateway> {
        let limiter = RateLimiter::token_bucket(10_000, 10_000.0).unwrap();
        let retry = RetryPolicy {
            max_retries_throttled: 0,
            max_retries_transient: 0,
            backoff_base: Duration::from_millis(1),
            ..RetryPolicy::default()
        };
        Arc::new(HttpGateway::with_transport(transport, limiter).with_retry_policy(retry))
    }

    struct WithDispatch<F> {
        dispatch: tracing::Dispatch,
        fut: std::pin::Pin<Box<F>>,
    }

    impl<F: std::future::Future> std::future::Future for WithDispatch<F> {
        type Output = F::Output;
        fn poll(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Self::Output> {
            let d = self.dispatch.clone();
            tracing::dispatcher::with_default(&d, || self.fut.as_mut().poll(cx))
        }
    }

    fn with_dispatch<F: std::future::Future>(
        dispatch: &tracing::Dispatch,
        fut: F,
    ) -> WithDispatch<F> {
        WithDispatch {
            dispatch: dispatch.clone(),
            fut: Box::pin(fut),
        }
    }

    #[tokio::test]
    async fn secrets_never_leak() {
        let bea_key = "00000000-1111-2222-3333-444444444444";
        let eia_key = "EIATESTKEY0123456789";

        let log_buf = SharedBuf::default();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(log_buf.clone())
            .finish();
        let dispatch = tracing::Dispatch::new(subscriber);

        let now: Timestamp = "2026-12-08T12:00:00Z".parse().unwrap();

        // 1. BEA fetch + TET query/payload + loggable_url under TRACE subscriber.
        let t_bea = Arc::new(ScriptedTransport::new());
        t_bea.push(RawResponse {
            status: 200,
            retry_after: None,
            body: include_bytes!("fixtures/bea/success.json").to_vec(),
        });
        t_bea.push(RawResponse {
            status: 200,
            retry_after: None,
            body: include_bytes!("fixtures/bea/success.json").to_vec(),
        });
        let bea = Bea::new(
            fast_gateway(Arc::clone(&t_bea)),
            SecretString::new(bea_key),
            Arc::new(NoReleases),
            Arc::new(FixedClock(now)),
        )
        .unwrap();
        let bea_gw_req = bea
            .build_request(
                common::ids::BeaDataset::Nipa,
                "T10101",
                common::ids::BeaFrequency::Q,
                "2025,2026",
            )
            .unwrap();
        let bea_loggable = bea_gw_req.loggable_url();
        assert!(
            !bea_loggable.contains(bea_key),
            "BEA key leaked in loggable_url: {bea_loggable}"
        );
        assert!(
            !format!("{bea_gw_req:?}").contains(bea_key),
            "BEA key leaked in GatewayRequest Debug"
        );
        let bea_out = with_dispatch(
            &dispatch,
            bea.fetch_many(
                &[SeriesId::new("bea:NIPA/T10101/A191RL/Q").unwrap()],
                Some(date(2025, 1, 1)),
                Some(date(2026, 12, 31)),
                now,
            ),
        )
        .await
        .unwrap();
        let bea_prov_req = ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new("bea:NIPA/T10101/A191RL/Q").unwrap()),
            as_of_date: now,
            start: Some(date(2025, 1, 1)),
            end: Some(date(2026, 12, 31)),
        };
        let bea_query = bea.transform_query(&bea_prov_req).unwrap();
        let bea_payload = with_dispatch(&dispatch, bea.extract_raw(&bea_query))
            .await
            .unwrap();

        // 2. EIA fetch + TET query/payload + loggable_url under TRACE subscriber.
        let t_eia = Arc::new(ScriptedTransport::new());
        t_eia.push(RawResponse {
            status: 200,
            retry_after: None,
            body: include_bytes!("fixtures/eia/success.json").to_vec(),
        });
        t_eia.push(RawResponse {
            status: 200,
            retry_after: None,
            body: include_bytes!("fixtures/eia/success.json").to_vec(),
        });
        let eia_cfg = EiaConfig {
            api_key: Some(SecretString::new(eia_key)),
            allow_bulk: false,
        };
        let eia = Eia::new(
            fast_gateway(Arc::clone(&t_eia)),
            eia_cfg.clone(),
            Arc::new(NoReleases),
            Arc::new(FixedClock(now)),
        )
        .unwrap();
        let eia_key_parsed_for_req =
            common::ids::parse_eia_id(&SeriesId::new("eia:PET.WCESTUS1.W").unwrap()).unwrap();
        let eia_gw_req = eia.discovery_request(&eia_key_parsed_for_req).unwrap();
        let eia_loggable = eia_gw_req.loggable_url();
        assert!(
            !eia_loggable.contains(eia_key),
            "EIA key leaked in loggable_url: {eia_loggable}"
        );
        assert!(
            !format!("{eia_gw_req:?}").contains(eia_key),
            "EIA key leaked in GatewayRequest Debug"
        );
        let eia_out = with_dispatch(
            &dispatch,
            eia.fetch_many(
                &[SeriesId::new("eia:PET.WCESTUS1.W").unwrap()],
                None,
                None,
                now,
            ),
        )
        .await
        .unwrap();
        let eia_prov_req = ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new("eia:PET.WCESTUS1.W").unwrap()),
            as_of_date: now,
            start: None,
            end: None,
        };
        let eia_query = eia.transform_query(&eia_prov_req).unwrap();
        let eia_payload = with_dispatch(&dispatch, eia.extract_raw(&eia_query))
            .await
            .unwrap();

        // 3. BLS request has no query, Auth::None, and no registrationkey member.
        let t_bls = Arc::new(ScriptedTransport::new());
        t_bls.push(RawResponse {
            status: 200,
            retry_after: None,
            body: include_bytes!("fixtures/bls/success_object.json").to_vec(),
        });
        let bls = Bls::new(
            fast_gateway(Arc::clone(&t_bls)),
            Arc::new(NoReleases),
            Arc::new(FixedClock(now)),
        )
        .unwrap();
        let _bls_out = bls
            .fetch_many(
                &[SeriesId::new("bls:CUUR0000SA0").unwrap()],
                Some(date(2025, 1, 1)),
                Some(date(2026, 12, 31)),
                now,
            )
            .await
            .unwrap();

        for r in t_bls.requests() {
            assert!(r.url.query().is_none());
            assert!(matches!(r.auth, Auth::None));
            let val: sonic_rs::Value = sonic_rs::from_slice(r.body.as_ref().unwrap()).unwrap();
            assert!(!val.as_object().unwrap().contains_key(&"registrationkey"));
        }

        // Check BEA & EIA recorded URLs (redacted), Debug outputs, error displays, and TRACE logs.
        for r in t_bea.requests().into_iter().chain(t_eia.requests()) {
            let redacted = redact_url(r.url.as_str());
            assert!(!redacted.contains(bea_key), "BEA key leaked in redact_url");
            assert!(!redacted.contains(eia_key), "EIA key leaked in redact_url");
            let dbg = format!("{r:?}");
            assert!(
                !dbg.contains(bea_key),
                "BEA key leaked in RecordedRequest Debug"
            );
            assert!(
                !dbg.contains(eia_key),
                "EIA key leaked in RecordedRequest Debug"
            );
        }

        for dbg in [
            format!("{bea:?}"),
            format!("{bea_out:?}"),
            format!("{bea_query:?}"),
            format!("{bea_payload:?}"),
            format!("{eia_cfg:?}"),
            format!("{eia:?}"),
            format!("{eia_out:?}"),
            format!("{eia_query:?}"),
            format!("{eia_payload:?}"),
        ] {
            assert!(!dbg.contains(bea_key), "BEA key leaked in Debug: {dbg}");
            assert!(!dbg.contains(eia_key), "EIA key leaked in Debug: {dbg}");
        }

        // Error fixtures Display must never leak either key.
        let bea_key_parsed =
            common::ids::parse_bea_id(&SeriesId::new("bea:NIPA/T10101/A191RL/Q").unwrap()).unwrap();
        for err_fix in [
            include_bytes!("fixtures/bea/error_code1.json").as_slice(),
            include_bytes!("fixtures/bea/error_code7.json").as_slice(),
            include_bytes!("fixtures/bea/error_results_array.json").as_slice(),
        ] {
            let err = bea::parse_response(err_fix, &bea_key_parsed, &mut UsDiagnostics::default())
                .unwrap_err();
            let text = format!("{err} / {err:?}");
            assert!(!text.contains(bea_key));
        }
        let eia_key_parsed =
            common::ids::parse_eia_id(&SeriesId::new("eia:PET.WCESTUS1.W").unwrap()).unwrap();
        let eia_err = eia::parse_page(
            include_bytes!("fixtures/eia/error_rate_limit.json"),
            &eia_key_parsed,
            &mut UsDiagnostics::default(),
        )
        .unwrap_err();
        let eia_text = format!("{eia_err} / {eia_err:?}");
        assert!(!eia_text.contains(eia_key));

        let logs = String::from_utf8(log_buf.0.lock().unwrap().clone()).unwrap();
        assert!(
            !logs.is_empty(),
            "TRACE subscriber must capture gateway log output"
        );
        assert!(!logs.contains(bea_key), "BEA key leaked in TRACE logs");
        assert!(!logs.contains(eia_key), "EIA key leaked in TRACE logs");
    }
}
