//! Offline contract tests of the DBnomics connector (SPEC-0033 §4.7, §7).
//!
//! PF-5(b) is **absent** on `main` (the gateway exposes no redirect target), so only
//! the `PF5B_ABSENT` branch is asserted: a `:latest` 3xx gives
//! `ReleaseResolutionUnavailable`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::date;

use super::DbnomicsProvider;
use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
use crate::macro_intl::address::DbnReleasePin;
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::licence::ExportClass;
use crate::macro_intl::model::{KnownAtBasis, ObsWindow, SeriesCapture};
use crate::macro_intl::pit::MIXED_HISTORY_PROJECTION;
use crate::macro_intl::source::{MacroIntlProvider, MacroIntlSource};
use crate::macro_intl::test_support::{
    addr, assert_capture_invariants, assert_logs_clean, assert_requests_clean, clock_at,
    fixture_text, ok_fixture, oversized, pit_request, resolver, run_provider, scripted, sid,
    status, ts, with_captured_logs,
};

const WEO_RELEASE: &str = "DBN:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change";
const WEO_LATEST: &str = "DBN:IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change";
const WEO_PLAIN: &str = "DBN:IMF/WEO/BRA.NGDP_RPCH.pcent_change";
const WEO_ID: &str = "dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change";
const EXR: &str = "DBN:ECB/EXR/M.USD.EUR.SP00.A";
const DBN_CAPTURED_AT: &str = "2026-12-07T00:00:00Z";

fn provider(gateway: HttpGateway) -> DbnomicsProvider {
    DbnomicsProvider::new(gateway, clock_at(DBN_CAPTURED_AT)).unwrap()
}

async fn capture(
    transport: &ScriptedTransport,
    p: &DbnomicsProvider,
    input: &str,
    window: ObsWindow,
) -> Result<SeriesCapture, MacroIntlError> {
    let a = addr(input);
    let out = p.fetch_capture(&a, window, &[]).await;
    assert_requests_clean(transport);
    out
}

fn paths(t: &ScriptedTransport) -> Vec<String> {
    t.requests()
        .iter()
        .map(|r| r.url.path().to_owned())
        .collect()
}

#[tokio::test]
async fn release_pin_v9() {
    let (t, g) = scripted();
    t.push(ok_fixture("dbn_release.json"));
    let cap = capture(&t, &provider(g), WEO_RELEASE, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.address.series_id, sid(WEO_ID));
    assert_eq!(
        paths(&t),
        vec!["/v22/series/IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change"]
    );
    let q = t.requests()[0].url.query().unwrap().to_owned();
    assert!(q.contains("observations=1") && q.contains("metadata=true"));
    assert_eq!(cap.observations.len(), 5);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::DatasetIndexed);
        assert_eq!(o.obs.known_at, ts("2025-05-15T11:13:27.379Z"));
        assert!(o.obs.vintage_id.as_str().starts_with("dbnomics.i.2025-04-"));
        let year = o.obs.observation_date.year();
        let future = year >= 2025;
        assert_eq!(o.flags.projection, future, "{year}");
        assert_eq!(o.flags.projection_by_period, future, "{year}");
        assert_eq!(o.obs.is_preliminary, future, "{year}");
        assert_eq!(o.flags.raw, "");
    }
    assert_eq!(cap.diagnostics.projection_by_period, 3);
    assert!(cap.meta.notes.contains(&MIXED_HISTORY_PROJECTION));
    assert!(cap.meta.licence.share_alike);
    assert_eq!(cap.meta.licence.export_class, ExportClass::PersonalUse);
    assert!(cap.meta.licence.attribution.contains("via DBnomics"));
}

#[tokio::test]
async fn plain_dataset_is_one_request_and_na_is_missing() {
    let (t, g) = scripted();
    t.push(ok_fixture("dbn_monthly_na.json"));
    let cap = capture(&t, &provider(g), EXR, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(paths(&t), vec!["/v22/series/ECB/EXR/M.USD.EUR.SP00.A"]);
    assert_eq!(cap.diagnostics.rows_in, 3);
    assert_eq!(cap.diagnostics.missing, 1);
    assert_eq!(cap.observations.len(), 2);
    assert!(cap.meta.notes.is_empty());
    assert!(cap.meta.licence.share_alike);
    assert_eq!(cap.meta.licence.export_class, ExportClass::PersonalUse);
    assert!(cap.observations[0]
        .obs
        .vintage_id
        .as_str()
        .starts_with("dbnomics.i-"));
}

#[tokio::test]
async fn bad_payloads_are_rejected() {
    let mismatch = "DBN:ECB/EXR/M.USD+ZZZ.EUR.SP00.A";
    for (file, input, want) in [
        ("dbn_unknown_freq.json", EXR, "freq"),
        ("dbn_two_docs.json", EXR, "single"),
        ("dbn_period_mismatch.json", EXR, "parse"),
        ("dbn_errors.json", EXR, "errors"),
        ("dbn_series_code_mismatch.json", mismatch, "series"),
    ] {
        let (t, g) = scripted();
        t.push(ok_fixture(file));
        let err = capture(&t, &provider(g), input, ObsWindow::ALL)
            .await
            .unwrap_err();
        let ok = match want {
            "freq" => {
                matches!(&err, MacroIntlError::UnsupportedFrequency { raw } if raw == "bi-monthly")
            }
            "single" => matches!(err, MacroIntlError::NotASingleSeries),
            "parse" => matches!(err, MacroIntlError::Parse { .. }),
            "errors" => {
                matches!(&err, MacroIntlError::SourceRejected { code, .. } if code == "dbn_errors")
            }
            _ => matches!(
                &err,
                MacroIntlError::IdentityMismatch { component: "series", returned, .. }
                    if returned == "M.USD.EUR.SP00.A"
            ),
        };
        assert!(ok, "{file}: {err:?}");
        assert_eq!(t.requests().len(), 1);
    }
}

#[tokio::test]
async fn latest_redirect_is_unavailable_pf5b_absent() {
    let (t, g) = scripted();
    t.push(status(302));
    let err = capture(&t, &provider(g), WEO_LATEST, ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::ReleaseResolutionUnavailable));
    assert_eq!(
        paths(&t),
        vec!["/v22/series/IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change"]
    );
}

#[tokio::test]
async fn stored_release_based_id_pf5b_absent() {
    let r = resolver();
    let a = r.from_series_id(&sid(WEO_ID)).unwrap();
    assert!(matches!(
        a.target,
        crate::macro_intl::address::AddressTarget::Dbn {
            release: DbnReleasePin::None,
            ..
        }
    ));
    let (t, g) = scripted();
    t.push(status(404));
    t.push(status(302));
    let dbn = MacroIntlProvider::new(provider(g), r);
    let err = run_provider(&dbn, &pit_request(WEO_ID, ts(DBN_CAPTURED_AT)))
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("release resolution is unavailable"),
        "{err}"
    );
    assert_requests_clean(&t);
    assert_eq!(
        paths(&t),
        vec![
            "/v22/series/IMF/WEO/BRA.NGDP_RPCH.pcent_change",
            "/v22/series/IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change",
        ]
    );
}

#[tokio::test]
async fn unknown_series_is_not_found_after_two_requests() {
    let (t, g) = scripted();
    t.push(status(404));
    t.push(status(404));
    let err = capture(&t, &provider(g), WEO_PLAIN, ObsWindow::ALL)
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::NotFound { .. }), "{err:?}");
    assert_eq!(t.requests().len(), 2);
}

#[tokio::test]
async fn explicit_pins_never_fall_back() {
    for (input, resp, want) in [
        (WEO_RELEASE, status(404), "not_found"),
        (WEO_LATEST, status(404), "not_found"),
        (WEO_PLAIN, status(400), "rejected"),
    ] {
        let (t, g) = scripted();
        t.push(resp);
        let err = capture(&t, &provider(g), input, ObsWindow::ALL)
            .await
            .unwrap_err();
        let ok = match want {
            "not_found" => matches!(err, MacroIntlError::NotFound { .. }),
            _ => matches!(err, MacroIntlError::SourceRejected { .. }),
        };
        assert!(ok, "{input}: {err:?}");
        assert_eq!(t.requests().len(), 1, "{input}");
    }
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
        let err = capture(&t, &provider(g), WEO_RELEASE, ObsWindow::ALL)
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
async fn stamp_without_offset_is_unusable_v19() {
    let body =
        fixture_text("dbn_release.json").replace("2025-05-15T11:13:27.379Z", "2025-05-15T11:13:27");
    let (t, g) = scripted();
    t.push(RawResponse::ok(body));
    let cap = capture(&t, &provider(g), WEO_RELEASE, ObsWindow::ALL)
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.stamp, None);
    assert_eq!(cap.diagnostics.stamp_unusable, 1);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(o.obs.known_at, ts(DBN_CAPTURED_AT));
        assert!(o.obs.vintage_id.as_str().starts_with("dbnomics.c-"));
    }
}

#[tokio::test]
async fn vintage_depends_on_release_not_on_window() {
    let other_release = fixture_text("dbn_release.json").replace("WEO:2025-04", "WEO:2024-10");
    let (t, g) = scripted();
    t.push(ok_fixture("dbn_release.json"));
    t.push(ok_fixture("dbn_release.json"));
    t.push(RawResponse::ok(other_release));
    let p = provider(g);
    let all = capture(&t, &p, WEO_RELEASE, ObsWindow::ALL).await.unwrap();
    let narrow = capture(
        &t,
        &p,
        WEO_RELEASE,
        ObsWindow {
            start: None,
            end: Some(date(2024, 12, 31)),
        },
    )
    .await
    .unwrap();
    assert_capture_invariants(&narrow);
    assert_eq!(narrow.observations.len(), 2);
    for o in &narrow.observations {
        let same = all
            .observations
            .iter()
            .find(|a| a.obs.observation_date == o.obs.observation_date)
            .unwrap();
        assert_eq!(same.obs.vintage_id, o.obs.vintage_id);
    }
    let older = capture(
        &t,
        &p,
        "DBN:IMF/WEO:2024-10/BRA.NGDP_RPCH.pcent_change",
        ObsWindow::ALL,
    )
    .await
    .unwrap();
    for (a, b) in all.observations.iter().zip(&older.observations) {
        assert_eq!(a.obs.observation_date, b.obs.observation_date);
        assert_ne!(a.obs.vintage_id, b.obs.vintage_id);
    }
}

#[test]
fn logs_never_carry_query_strings() {
    let (t, g) = scripted();
    t.push(ok_fixture("dbn_release.json"));
    let p = provider(g);
    let a = addr(WEO_RELEASE);
    let (out, logs) = with_captured_logs(p.fetch_capture(&a, ObsWindow::ALL, &[]));
    out.unwrap();
    assert_requests_clean(&t);
    assert_logs_clean(&logs, &t);
}
