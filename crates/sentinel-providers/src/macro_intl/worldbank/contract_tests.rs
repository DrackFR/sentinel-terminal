//! Offline contract tests of the World Bank connector (SPEC-0033 §4.6, §7).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::date;

use super::{parse_area_table, WbMeta, WorldBankProvider};
use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::licence::ExportClass;
use crate::macro_intl::model::{KnownAtBasis, ObsWindow, SeriesCapture};
use crate::macro_intl::source::{MacroIntlProvider, MacroIntlSource};
use crate::macro_intl::test_support::{
    addr, assert_capture_invariants, assert_logs_clean, assert_requests_clean, assert_unsupported,
    clock_at, fixture, fixture_text, ok_fixture, oversized, pit_request, resolver, run_provider,
    scripted, status, ts, with_captured_logs, CAPTURED_AT,
};

const GDP_BRA: &str = "WB:NY.GDP.MKTP.KD.ZG/BRA";
const WB_CAPTURED_AT: &str = "2026-12-07T23:31:00Z";

fn provider(gateway: HttpGateway) -> WorldBankProvider {
    WorldBankProvider::new(gateway, clock_at(WB_CAPTURED_AT)).unwrap()
}

async fn capture(
    transport: &ScriptedTransport,
    p: &WorldBankProvider,
    input: &str,
    window: ObsWindow,
) -> Result<SeriesCapture, MacroIntlError> {
    let a = addr(input);
    let out = p.fetch_capture(&a, window, &[]).await;
    assert_requests_clean(transport);
    out
}

fn push_pages(t: &ScriptedTransport, page2: &str) {
    t.push(ok_fixture("wb_series_page1.json"));
    t.push(ok_fixture(page2));
}

#[tokio::test]
async fn two_pages_merge_sorted_with_one_stamp() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    let p = provider(g);
    let cap = capture(&t, &p, GDP_BRA, ObsWindow::ALL).await.unwrap();
    assert_capture_invariants(&cap);

    let dates: Vec<_> = cap
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert_eq!(
        dates,
        vec![date(2023, 1, 1), date(2024, 1, 1), date(2025, 1, 1)]
    );
    assert_eq!(cap.diagnostics.rows_in, 4);
    assert_eq!(cap.diagnostics.missing, 1);
    assert_eq!(cap.diagnostics.page_stamp_mismatch, 0);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::SourceStampDate);
        // V1: the start of D + 1 at UTC-12, never midnight UTC.
        assert_eq!(o.obs.known_at, ts("2026-11-12T12:00:00Z"));
        assert!(o.obs.vintage_id.as_str().starts_with("worldbank.s-"));
    }
    assert_eq!(
        cap.meta.licence.export_class,
        ExportClass::AttributionRequired
    );
    assert_eq!(cap.meta.licence.licence, "CC-BY-4.0");
    assert_eq!(
        cap.meta.title.as_deref(),
        Some("GDP growth (annual %), synthetic")
    );

    // Fan-out: pages + 1 (metadata).
    let seen = t.requests();
    assert_eq!(seen.len(), 3);
    let first = &seen[0].url;
    assert_eq!(first.path(), "/v2/country/BRA/indicator/NY.GDP.MKTP.KD.ZG");
    let query = first.query().unwrap();
    assert!(query.contains("per_page=1000"));
    assert!(query.contains("format=json"));
    assert!(!query.contains("scale"));
    assert!(seen[1].url.query().unwrap().contains("page=2"));
    assert_eq!(
        seen[2].url.path(),
        "/v2/sources/2/series/NY.GDP.MKTP.KD.ZG/metadata"
    );
}

#[tokio::test]
async fn page_stamp_mismatch_falls_back_to_capture_v17() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2_stamp_mismatch.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    let p = provider(g);
    let cap = capture(&t, &p, GDP_BRA, ObsWindow::ALL).await.unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.stamp, None);
    assert_eq!(cap.diagnostics.page_stamp_mismatch, 1);
    assert!(!cap.observations.is_empty());
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(o.obs.known_at, ts(WB_CAPTURED_AT));
        assert!(o.obs.vintage_id.as_str().starts_with("worldbank.c-"));
    }
    // Exactly 2 data requests, no re-fetch.
    let data = t
        .requests()
        .iter()
        .filter(|r| r.url.path().starts_with("/v2/country/"))
        .count();
    assert_eq!(data, 2);
}

#[tokio::test]
async fn error_message_with_http_200_is_source_rejected() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_error_120.json"));
    let err = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::SourceRejected { code, .. } if code == "wb_120"),
        "{err:?}"
    );
}

#[tokio::test]
async fn empty_answer_is_ok_and_empty() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_empty.json"));
    t.push(ok_fixture("wb_meta_ccby.json"));
    let cap = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert!(cap.observations.is_empty());
    assert!(cap.freshness.lagging);
    assert_eq!(cap.freshness.latest_observation, None);
}

#[tokio::test]
async fn other_source_is_rejected() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_source_57.json"));
    let err = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::UnsupportedWbSource { source_id } if source_id == "57"),
        "{err:?}"
    );
}

#[tokio::test]
async fn custom_licence_type_is_personal_use() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_other.json"));
    let cap = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.meta.licence.export_class, ExportClass::PersonalUse);
    assert_eq!(cap.meta.licence.licence, "LicenseRef-WB-Custom");
}

#[tokio::test]
async fn metadata_failure_keeps_data_as_personal_use() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(status(500));
    let cap = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.observations.len(), 3);
    assert_eq!(cap.meta.licence.export_class, ExportClass::PersonalUse);
}

#[tokio::test]
async fn legacy_area_alias_fails_identity() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_area_alias.json"));
    let err = capture(&t, &provider(g), "WB:NY.GDP.MKTP.KD.ZG/ROM", ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::IdentityMismatch { component: "area", returned, .. } if returned == "ROU"),
        "{err:?}"
    );
}

#[tokio::test]
async fn other_indicator_fails_identity() {
    let body = fixture_text("wb_series_page1.json").replace(
        "\"id\": \"NY.GDP.MKTP.KD.ZG\"",
        "\"id\": \"NY.GDP.MKTP.CD\"",
    );
    let (t, g) = scripted();
    t.push(RawResponse::ok(body));
    let err = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &err,
            MacroIntlError::IdentityMismatch {
                component: "indicator",
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn forecast_rows_are_projections() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_series_forecast.json"));
    t.push(ok_fixture("wb_meta_ccby.json"));
    let cap = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    let forecast: Vec<_> = cap
        .observations
        .iter()
        .filter(|o| o.flags.raw == "F")
        .collect();
    assert_eq!(forecast.len(), 2);
    for o in forecast {
        assert!(o.flags.projection);
        assert!(o.obs.is_preliminary);
    }
    let y2025 = cap
        .observations
        .iter()
        .find(|o| o.period_label == "2025")
        .unwrap();
    assert!(!y2025.flags.projection);
    assert!(!y2025.obs.is_preliminary);
}

#[tokio::test]
async fn vintage_is_independent_of_the_window() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    push_pages(&t, "wb_series_page2.json");
    let p = provider(g);
    let all = capture(&t, &p, GDP_BRA, ObsWindow::ALL).await.unwrap();
    let narrow = capture(
        &t,
        &p,
        GDP_BRA,
        ObsWindow {
            start: Some(date(2024, 1, 1)),
            end: None,
        },
    )
    .await
    .unwrap();
    assert_capture_invariants(&narrow);
    assert_eq!(narrow.observations.len(), 2);
    assert_eq!(narrow.diagnostics.out_of_window, 1);
    for o in &narrow.observations {
        let same = all
            .observations
            .iter()
            .find(|a| a.obs.observation_date == o.obs.observation_date)
            .unwrap();
        assert_eq!(same.obs.vintage_id, o.obs.vintage_id);
    }
    // Metadata is cached: 3 + 2 requests.
    assert_eq!(t.requests().len(), 5);
}

/// §4.3.3: freshness is computed from the latest emittable observation before the
/// window filter, so a historical window of a current series is not `Stale`.
#[tokio::test]
async fn narrow_window_keeps_freshness_of_the_series() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    push_pages(&t, "wb_series_page2.json");
    let p = provider(g);
    let all = capture(&t, &p, GDP_BRA, ObsWindow::ALL).await.unwrap();
    assert!(!all.freshness.lagging);
    assert_eq!(all.freshness.latest_observation, Some(date(2025, 1, 1)));

    let narrow = capture(
        &t,
        &p,
        GDP_BRA,
        ObsWindow {
            start: None,
            end: Some(date(2023, 12, 31)),
        },
    )
    .await
    .unwrap();
    assert_capture_invariants(&narrow);
    let dates: Vec<_> = narrow
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert_eq!(dates, vec![date(2023, 1, 1)]);
    // 2023 alone would be lagging (A: more than 730 days after 2024-01-01).
    assert!(
        crate::macro_intl::model::FreshnessHint::compute(
            narrow.meta.frequency,
            Some(date(2023, 1, 1)),
            narrow.captured_at
        )
        .lagging
    );
    assert_eq!(narrow.freshness, all.freshness);
    assert!(!narrow.freshness.lagging);
    assert_eq!(
        narrow.freshness.badge(),
        sentinel_core::FreshnessBadge::DelayedEod
    );
}

#[tokio::test]
async fn gateway_errors_map_per_spec() {
    for (resp, want) in [
        (status(404), "not_found"),
        (status(400), "rejected"),
        (status(413), "too_large"),
        (oversized(), "parse"),
    ] {
        let (t, g) = scripted();
        t.push(resp);
        let err = capture(&t, &provider(g), GDP_BRA, ObsWindow::ALL)
            .await
            .unwrap_err();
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
async fn area_table_and_aggregate_marker() {
    let (t, g) = scripted();
    t.push(ok_fixture("wb_country.json"));
    let body = fixture_text("wb_series_forecast.json")
        .replace("\"BRA\"", "\"WLD\"")
        .replace("\"BR\"", "\"1W\"");
    t.push(RawResponse::ok(body));
    t.push(ok_fixture("wb_meta_ccby.json"));
    let p = provider(g);
    let table = p.load_area_table().await.unwrap();
    assert_eq!(table.len(), 4);
    assert!(table.is_aggregate_id("WLD"));
    let cap = capture(&t, &p, "WB:NY.GDP.MKTP.KD.ZG/WLD", ObsWindow::ALL)
        .await
        .unwrap();
    assert!(cap
        .meta
        .dimensions
        .contains(&("aggregate".to_owned(), "true".to_owned())));
    let q = t.requests()[0].url.query().unwrap().to_owned();
    assert!(q.contains("per_page=400"));
}

#[test]
fn logs_never_carry_query_strings() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    let p = provider(g);
    let a = addr(GDP_BRA);
    let (out, logs) = with_captured_logs(p.fetch_capture(&a, ObsWindow::ALL, &[]));
    out.unwrap();
    assert_requests_clean(&t);
    assert_logs_clean(&logs, &t);
}

#[tokio::test]
async fn adapter_rejects_foreign_and_non_canonical_ids_without_requests() {
    let (t, g) = scripted();
    let wb = MacroIntlProvider::new(provider(g), resolver());
    for id in [
        "wb:ny.gdp.mktp.kd.zg/bra",
        "estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA",
        "fred.CPIAUCSL",
    ] {
        let err = run_provider(&wb, &pit_request(id, ts(CAPTURED_AT)))
            .await
            .unwrap_err();
        assert_unsupported(&err);
    }
    assert!(t.requests().is_empty());
}

#[tokio::test]
async fn adapter_serves_canonical_ids() {
    let (t, g) = scripted();
    push_pages(&t, "wb_series_page2.json");
    t.push(ok_fixture("wb_meta_ccby.json"));
    let wb = MacroIntlProvider::new(provider(g), resolver());
    let rows = run_provider(
        &wb,
        &pit_request("wb:NY.GDP.MKTP.KD.ZG/BRA", ts(WB_CAPTURED_AT)),
    )
    .await
    .unwrap();
    assert_requests_clean(&t);
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .all(|r| r.source_provider.as_str() == "worldbank"));
}

#[test]
fn metadata_and_area_parsers() {
    let meta = super::parse_metadata(&fixture("wb_meta_ccby.json")).unwrap();
    assert_eq!(
        meta,
        WbMeta {
            indicator_name: Some("GDP growth (annual %), synthetic".into()),
            unit: Some("Percent, synthetic".into()),
            license_type: Some("CC BY-4.0".into()),
            source: Some("Synthetic national accounts office".into()),
        }
    );
    let table = parse_area_table(&fixture("wb_country.json")).unwrap();
    assert_eq!(table.len(), 4);
}
