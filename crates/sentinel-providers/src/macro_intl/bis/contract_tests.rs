//! Offline contract tests of the BIS connector (SPEC-0033 §4.10, §7).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::date;

use super::BisProvider;
use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::licence::ExportClass;
use crate::macro_intl::model::{KnownAtBasis, ObsWindow, SeriesCapture};
use crate::macro_intl::sdmx::url::BIS_ACCEPT;
use crate::macro_intl::source::MacroIntlSource;
use crate::macro_intl::test_support::{
    addr, assert_capture_invariants, assert_logs_clean, assert_requests_clean, clock_at,
    fixture_text, ok_fixture, oversized, scripted, status, ts, with_captured_logs, CAPTURED_AT,
};

const CBPOL: &str = "BIS:WS_CBPOL/M.US";
const DPP: &str = "BIS:WS_DPP/Q.US.3.2.1.3.6.0";
const PP_POINTER: &str = "https://www.bis.org/pages/statistics/pp-sources.pdf";
const PUBLICATION: &str = "https://example.org/synthetic/dpp-us-publication";

fn provider(gateway: HttpGateway) -> BisProvider {
    BisProvider::new(gateway, clock_at(CAPTURED_AT)).unwrap()
}

async fn capture_input(
    transport: &ScriptedTransport,
    p: &BisProvider,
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
    let out = capture_input(&t, &provider(g), input).await;
    assert_eq!(t.requests().len(), 1);
    out
}

#[tokio::test]
async fn cbpol_request_attributes_and_source() {
    let (t, g) = scripted();
    t.push(ok_fixture("bis_cbpol.csv"));
    let cap = capture_input(&t, &provider(g), CBPOL).await.unwrap();
    assert_capture_invariants(&cap);

    let seen = t.requests();
    assert_eq!(
        seen[0].url.path(),
        "/api/v2/data/dataflow/BIS/WS_CBPOL/+/M.US"
    );
    assert_eq!(seen[0].url.host_str(), Some("stats.bis.org"));
    assert_eq!(seen[0].accept, Some(BIS_ACCEPT));
    assert_eq!(
        seen[0].accept,
        Some("application/vnd.sdmx.data+csv;version=2.0.0")
    );

    assert_eq!(cap.observations.len(), 3);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(o.obs.known_at, ts(CAPTURED_AT));
        assert!(o.obs.vintage_id.as_str().starts_with("bis.c-"));
    }
    let m = &cap.meta;
    assert_eq!(m.structure.as_deref(), Some("BIS:WS_CBPOL(1.0)"));
    assert_eq!(m.title.as_deref(), Some("Policy rate, invented"));
    assert_eq!(m.unit.as_deref(), Some("368"));
    assert_eq!(m.decimals, Some(4));
    assert_eq!(
        m.upstream.as_deref(),
        Some("Synthetic Reserve Board, invented policy rate table")
    );
    assert!(m.licence.attribution.contains("Original source: "));
    assert_eq!(m.licence.export_class, ExportClass::AttributionRequired);
    assert!(!m.source_url.contains('?'));
}

#[tokio::test]
async fn property_prices_need_the_national_source() {
    let cap = capture_body("BIS:WS_SPP/Q.US.N.628", ok_fixture("bis_spp.csv"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.observations.len(), 2);
    let lic = &cap.meta.licence;
    assert!(
        lic.attribution
            .ends_with(&format!("National source: see {PP_POINTER} (US).")),
        "{}",
        lic.attribution
    );
    assert!(lic
        .restrictions
        .contains(&"bis.pp_national_source_required"));
    assert_eq!(lic.export_class, ExportClass::PersonalUse);
    assert_eq!(
        cap.meta.title.as_deref(),
        Some("United States - residential, invented")
    );
}

#[tokio::test]
async fn detailed_property_prices_with_attribute_row() {
    let cap = capture_body(DPP, ok_fixture("bis_dpp.csv")).await.unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.observations.len(), 3);
    assert_eq!(cap.diagnostics.attribute_rows, 1);
    assert_eq!(cap.diagnostics.rows_in, 3);
    let m = &cap.meta;
    assert_eq!(
        m.title.as_deref(),
        Some("Residential property prices, invented")
    );
    assert!(m.dimensions.contains(&(
        "compiling_org".to_owned(),
        "3 General Government".to_owned()
    )));
    assert!(m
        .dimensions
        .contains(&("publications".to_owned(), PUBLICATION.to_owned())));
    assert!(!m.licence.attribution.contains(PUBLICATION));
    assert!(m.licence.attribution.contains(PP_POINTER));
    assert!(m
        .licence
        .restrictions
        .contains(&"bis.pp_national_source_required"));
}

#[tokio::test]
async fn attribute_row_of_another_area_is_a_key_mismatch() {
    let body = fixture_text("bis_dpp.csv").replacen("I,,US,", "I,,GB,", 1);
    let err = capture_body(DPP, RawResponse::ok(body)).await.unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::KeyMismatch { position: 2, returned, .. } if returned == "GB"),
        "{err:?}"
    );
}

#[tokio::test]
async fn daily_gaps_are_kept() {
    let cap = capture_body("BIS:WS_CBPOL/D.US", ok_fixture("bis_daily_gaps.csv"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.diagnostics.rows_in, 5);
    assert_eq!(cap.diagnostics.missing, 1);
    let dates: Vec<_> = cap
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert_eq!(
        dates,
        vec![
            date(2026, 11, 5),
            date(2026, 11, 6),
            date(2026, 11, 10),
            date(2026, 11, 12),
        ]
    );
}

#[tokio::test]
async fn confidential_observations_are_skipped() {
    let cap = capture_body(CBPOL, ok_fixture("bis_obs_conf_c.csv"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.diagnostics.confidential, 1);
    assert_eq!(cap.observations.len(), 2);
}

#[tokio::test]
async fn bad_action_and_foreign_structure() {
    let err = capture_body(CBPOL, ok_fixture("bis_action_bad.csv"))
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::Parse { .. }), "{err:?}");
    let body = fixture_text("bis_cbpol.csv").replace("BIS:WS_CBPOL(1.0)", "BIS:WS_XYZ(1.0)");
    let err = capture_body(CBPOL, RawResponse::ok(body))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::IdentityMismatch { component: "structure_id", returned, .. }
            if returned == "BIS:WS_XYZ"),
        "{err:?}"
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
        let err = capture_body(CBPOL, resp).await.unwrap_err();
        let ok = match want {
            "not_found" => matches!(err, MacroIntlError::NotFound { .. }),
            "rejected" => matches!(err, MacroIntlError::SourceRejected { .. }),
            "too_large" => matches!(err, MacroIntlError::TooLarge { .. }),
            _ => matches!(err, MacroIntlError::Parse { .. }),
        };
        assert!(ok, "{want}: {err:?}");
    }
}

#[test]
fn logs_never_carry_query_strings() {
    let (t, g) = scripted();
    t.push(ok_fixture("bis_cbpol.csv"));
    let p = provider(g);
    let a = addr(CBPOL);
    let window = ObsWindow {
        start: Some(date(2026, 1, 1)),
        end: Some(date(2026, 12, 31)),
    };
    let (out, logs) = with_captured_logs(p.fetch_capture(&a, window, &[]));
    out.unwrap();
    assert_requests_clean(&t);
    assert!(t.requests()[0].url.query().unwrap().contains("TIME_PERIOD"));
    assert_logs_clean(&logs, &t);
}
