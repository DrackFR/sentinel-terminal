//! Offline contract tests of the Eurostat connector (SPEC-0033 §4.8, §7).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use jiff::civil::date;
use sentinel_core::ProviderId;

use super::EurostatProvider;
use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::licence::ExportClass;
use crate::macro_intl::model::{KnownAtBasis, ObsWindow, SeriesCapture};
use crate::macro_intl::register_macro_intl_providers;
use crate::macro_intl::source::{MacroIntlProvider, MacroIntlSource};
use crate::macro_intl::test_support::{
    addr, assert_capture_invariants, assert_logs_clean, assert_requests_clean, assert_unsupported,
    clock_at, fixture_text, ok_fixture, oversized, pit_request, resolver, run_provider, scripted,
    scripted_with, status, ts, with_captured_logs, CAPTURED_AT,
};
use crate::registry::ProviderRegistry;

const HICP: &str = "ESTAT:PRC_HICP_MINR/M.RCH_A.TOTAL.EA";
const HICP_ID: &str = "estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA";
const V3_KNOWN_AT: &str = "2026-12-01T10:00:00Z";

fn provider(gateway: HttpGateway) -> EurostatProvider {
    EurostatProvider::new(gateway, clock_at(CAPTURED_AT)).unwrap()
}

async fn capture_input(
    transport: &ScriptedTransport,
    p: &EurostatProvider,
    input: &str,
) -> Result<SeriesCapture, MacroIntlError> {
    let a = addr(input);
    let out = p.fetch_capture(&a, ObsWindow::ALL, &[]).await;
    assert_requests_clean(transport);
    out
}

async fn capture_body(input: &str, body: RawResponse) -> Result<SeriesCapture, MacroIntlError> {
    let (t, g) = scripted();
    t.push(body);
    capture_input(&t, &provider(g), input).await
}

#[tokio::test]
async fn hicp_request_stamp_and_flags_v3() {
    let (t, g) = scripted();
    t.push(ok_fixture("estat_hicp.json"));
    let cap = capture_input(&t, &provider(g), HICP).await.unwrap();
    assert_capture_invariants(&cap);

    let seen = t.requests();
    assert_eq!(seen.len(), 1);
    let url = seen[0].url.as_str();
    assert!(
        url.starts_with(
            "https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/PRC_HICP_MINR/M.RCH_A.TOTAL.EA?format=JSON&lang=EN"
        ),
        "{url}"
    );

    assert_eq!(cap.observations.len(), 4);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::SourceStampInstant);
        assert_eq!(o.obs.known_at, ts(V3_KNOWN_AT));
        assert!(!o.flags.projection_by_period);
        assert!(o.obs.vintage_id.as_str().starts_with("eurostat.s-"));
        let flagged = o.period_label == "2026-10";
        assert_eq!(o.obs.is_preliminary, flagged, "{}", o.period_label);
        assert_eq!(o.flags.raw, if flagged { "e" } else { "" });
    }
    assert!(cap.meta.notes.is_empty());
    assert_eq!(
        cap.meta.structure.as_deref(),
        Some("ESTAT:PRC_HICP_MINR(1.0)")
    );
    assert_eq!(cap.meta.source_url, "https://doi.org/10.2908/PRC_HICP_MINR");
    let lic = &cap.meta.licence;
    assert!(lic.attribution.contains("DOI 10.2908/PRC_HICP_MINR"));
    assert!(lic.attribution.contains("accessed 2026-12-07"));
    assert_eq!(lic.export_class, ExportClass::AttributionRequired);
    assert!(lic.restrictions.is_empty());
}

#[tokio::test]
async fn stamp_forms_v5_v6_v7() {
    for (file, want, basis) in [
        (
            "estat_no_offset_summer.json",
            "2026-07-15T09:00:00Z",
            KnownAtBasis::SourceStampInstant,
        ),
        (
            "estat_dst_fold.json",
            "2026-10-25T01:30:00Z",
            KnownAtBasis::SourceStampInstant,
        ),
        (
            "estat_date_only.json",
            "2026-12-01T23:00:00Z",
            KnownAtBasis::SourceStampDate,
        ),
    ] {
        let cap = capture_body(HICP, ok_fixture(file)).await.unwrap();
        assert_capture_invariants(&cap);
        assert!(!cap.observations.is_empty());
        for o in &cap.observations {
            assert_eq!(o.basis, basis, "{file}");
            assert_eq!(o.obs.known_at, ts(want), "{file}");
        }
    }
}

#[tokio::test]
async fn missing_updated_falls_back_to_capture_v18() {
    let body =
        fixture_text("estat_hicp.json").replace("\"updated\": \"2026-12-01T11:00:00+0100\",", "");
    assert!(!body.contains("\"updated\""));
    let cap = capture_body(HICP, RawResponse::ok(body)).await.unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.stamp, None);
    assert_eq!(cap.diagnostics.stamp_unusable, 1);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(o.obs.known_at, ts(CAPTURED_AT));
        assert!(o.obs.vintage_id.as_str().starts_with("eurostat.c-"));
    }
}

/// §4.4.1 and D3: an `updated` with an offset or annotation form that is none of the
/// three accepted forms is unusable. It must never be read as a Luxembourg wall-clock
/// time, which would put `known_at` hours before the true instant of the stamp.
#[tokio::test]
async fn unrecognised_updated_offset_falls_back_to_capture() {
    for updated in [
        "2026-12-01T10:00:00+00",
        "2026-12-01T10:00:00+00:00[UTC]",
        "2026-12-01T10:00:00+01:00:00",
        "2026-12-01T11:00:00-05",
    ] {
        let body = fixture_text("estat_hicp.json").replace(
            "\"updated\": \"2026-12-01T11:00:00+0100\"",
            &format!("\"updated\": \"{updated}\""),
        );
        assert!(body.contains(updated), "{updated}");
        let cap = capture_body(HICP, RawResponse::ok(body)).await.unwrap();
        assert_capture_invariants(&cap);
        assert_eq!(cap.stamp, None, "{updated}");
        assert_eq!(cap.diagnostics.stamp_unusable, 1, "{updated}");
        assert!(!cap.observations.is_empty());
        for o in &cap.observations {
            assert_eq!(o.basis, KnownAtBasis::Capture, "{updated}");
            assert_eq!(o.obs.known_at, ts(CAPTURED_AT), "{updated}");
            assert!(o.obs.vintage_id.as_str().starts_with("eurostat.c-"));
        }
    }
}

#[tokio::test]
async fn shape_errors() {
    let err = capture_body(HICP, ok_fixture("estat_multi.json"))
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::NotASingleSeries), "{err:?}");
    let err = capture_body(HICP, ok_fixture("estat_key_case.json"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::KeyMismatch { position: 4, requested, returned }
            if requested == "EA" && returned == "ea"),
        "{err:?}"
    );
}

#[tokio::test]
async fn sparse_daily_fx_keeps_only_values() {
    let cap = capture_body(
        "ESTAT:ERT_BIL_EUR_D/D.AVG.NAC.USD",
        ok_fixture("estat_sparse_fx.json"),
    )
    .await
    .unwrap();
    assert_capture_invariants(&cap);
    let dates: Vec<_> = cap
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert_eq!(
        dates,
        vec![
            date(2026, 11, 2),
            date(2026, 11, 3),
            date(2026, 11, 4),
            date(2026, 11, 5),
            date(2026, 11, 6),
            date(2026, 11, 9),
        ]
    );
    assert_eq!(cap.diagnostics.missing, 2);
    let lic = &cap.meta.licence;
    assert_eq!(lic.export_class, ExportClass::PersonalUse);
    assert!(lic.restrictions.contains(&"estat.third_party_ecb"));
}

#[tokio::test]
async fn non_eu_geo_is_personal_use() {
    let cap = capture_body(
        "ESTAT:PRC_HICP_MINR/M.RCH_A.TOTAL.US",
        ok_fixture("estat_geo_us.json"),
    )
    .await
    .unwrap();
    assert_capture_invariants(&cap);
    let lic = &cap.meta.licence;
    assert_eq!(lic.export_class, ExportClass::PersonalUse);
    assert!(lic.restrictions.contains(&"estat.non_eu_geo_noncommercial"));
}

#[tokio::test]
async fn combined_flags() {
    let cap = capture_body(HICP, ok_fixture("estat_flags_combined.json"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.observations.len(), 1);
    let o = &cap.observations[0];
    assert_eq!(o.flags.raw, "ep");
    assert!(o.flags.preliminary);
    assert!(o.obs.is_preliminary);
    assert_eq!(cap.diagnostics.missing, 2);
}

#[tokio::test]
async fn discontinued_dataset_carries_a_note() {
    let cap = capture_body(
        "ESTAT:PRC_HICP_MANR/M.RCH_A.TOTAL.EA",
        ok_fixture("estat_hicp.json"),
    )
    .await
    .unwrap();
    assert!(cap
        .meta
        .dimensions
        .iter()
        .any(|(k, v)| k == "note" && v.contains("PRC_HICP_MINR")));
}

#[tokio::test]
async fn gateway_errors_map_per_spec() {
    for (resp, want) in [
        (status(404), "not_found"),
        (status(400), "rejected"),
        (status(413), "too_large"),
        (oversized(), "parse"),
    ] {
        let err = capture_body(HICP, resp).await.unwrap_err();
        let ok = match want {
            "not_found" => matches!(err, MacroIntlError::NotFound { .. }),
            "rejected" => matches!(err, MacroIntlError::SourceRejected { .. }),
            "too_large" => matches!(err, MacroIntlError::TooLarge { .. }),
            _ => matches!(err, MacroIntlError::Parse { .. }),
        };
        assert!(ok, "{want}: {err:?}");
    }
}

#[tokio::test]
async fn adapter_filters_by_as_of() {
    let known = ts(V3_KNOWN_AT);
    let before = known - jiff::SignedDuration::from_secs(1);
    let after = known + jiff::SignedDuration::from_secs(1);
    for (as_of, want) in [(before, 0), (after, 4)] {
        let (t, g) = scripted();
        t.push(ok_fixture("estat_hicp.json"));
        let estat = MacroIntlProvider::new(provider(g), resolver());
        let rows = run_provider(&estat, &pit_request(HICP_ID, as_of))
            .await
            .unwrap();
        assert_requests_clean(&t);
        assert_eq!(rows.len(), want);
        assert!(rows
            .windows(2)
            .all(|w| w[0].observation_date < w[1].observation_date));
    }
}

#[tokio::test]
async fn adapter_rejects_foreign_and_non_canonical_ids_without_requests() {
    let (t, g) = scripted();
    let estat = MacroIntlProvider::new(provider(g), resolver());
    for id in [
        "estat:prc_hicp_minr/M.RCH_A.TOTAL.EA",
        "wb:NY.GDP.MKTP.KD.ZG/BRA",
        "bls:CUUR0000SA0",
    ] {
        let err = run_provider(&estat, &pit_request(id, ts(CAPTURED_AT)))
            .await
            .unwrap_err();
        assert_unsupported(&err);
    }
    assert!(t.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn shared_registry_limiter_spaces_requests() {
    let mut reg = ProviderRegistry::new();
    register_macro_intl_providers(&mut reg).unwrap();
    let limiter = reg.limiter(&ProviderId::new("eurostat").unwrap()).unwrap();
    let (t1, g1) = scripted_with(limiter.clone());
    let (t2, g2) = scripted_with(limiter);
    t1.push(ok_fixture("estat_hicp.json"));
    t1.push(ok_fixture("estat_hicp.json"));
    t2.push(ok_fixture("estat_hicp.json"));
    let (p1, p2) = (provider(g1), provider(g2));
    capture_input(&t1, &p1, HICP).await.unwrap();
    capture_input(&t1, &p1, HICP).await.unwrap();
    capture_input(&t2, &p2, HICP).await.unwrap();
    let r1 = t1.requests();
    let r2 = t2.requests();
    assert!(r1[1].at.duration_since(r1[0].at) >= Duration::from_secs(2));
    assert!(r2[0].at.duration_since(r1[1].at) >= Duration::from_secs(2));
}

#[test]
fn logs_never_carry_query_strings() {
    let (t, g) = scripted();
    t.push(ok_fixture("estat_hicp.json"));
    let p = provider(g);
    let a = addr(HICP);
    let window = ObsWindow {
        start: Some(date(2026, 1, 1)),
        end: Some(date(2026, 12, 31)),
    };
    let (out, logs) = with_captured_logs(p.fetch_capture(&a, window, &[]));
    out.unwrap();
    assert_requests_clean(&t);
    assert!(t.requests()[0]
        .url
        .query()
        .unwrap()
        .contains("startPeriod=2026"));
    assert_logs_clean(&logs, &t);
}
