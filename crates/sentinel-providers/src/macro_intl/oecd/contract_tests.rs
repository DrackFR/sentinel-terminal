//! Offline contract tests of the OECD connector (SPEC-0033 §4.9, §7).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::date;
use sentinel_core::{select_pit_series, MacroObservation, PointInTimeQuery};

use super::OecdProvider;
use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
use crate::macro_intl::error::MacroIntlError;
use crate::macro_intl::licence::ExportClass;
use crate::macro_intl::model::{KnownAtBasis, ObsWindow, SeriesCapture};
use crate::macro_intl::pit::MIXED_HISTORY_PROJECTION;
use crate::macro_intl::source::MacroIntlSource;
use crate::macro_intl::test_support::{
    addr, assert_capture_invariants, assert_logs_clean, assert_requests_clean, clock_at,
    ok_fixture, oversized, scripted, status, ts, with_captured_logs, CAPTURED_AT,
};

const CLI: &str = "OECD:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H";
const EO: &str = "OECD:OECD.ECO.MAD/DSD_EO@DF_EO/USA.GDPV_ANNPCT.A";

fn provider(gateway: HttpGateway) -> OecdProvider {
    OecdProvider::new(gateway, clock_at(CAPTURED_AT)).unwrap()
}

async fn capture_input(
    transport: &ScriptedTransport,
    p: &OecdProvider,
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
async fn cli_request_bom_sorting_and_capture_basis_v10() {
    let (t, g) = scripted();
    t.push(ok_fixture("oecd_cli.csv"));
    let cap = capture_input(&t, &provider(g), CLI).await.unwrap();
    assert_capture_invariants(&cap);

    let url = t.requests()[0].url.as_str().to_owned();
    assert!(
        url.ends_with(
            "/data/OECD.SDD.STES,DSD_STES@DF_CLI,/USA.M.LI.IX._Z.AA.IX._Z.H?format=csvfile"
        ),
        "{url}"
    );
    assert!(url.starts_with("https://sdmx.oecd.org/public/rest/"));

    let dates: Vec<_> = cap
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert_eq!(
        dates,
        vec![date(2026, 6, 1), date(2026, 7, 1), date(2026, 8, 1)]
    );
    assert_eq!(
        cap.meta.structure.as_deref(),
        Some("OECD.SDD.STES:DSD_STES@DF_CLI(4.1)")
    );
    assert_eq!(cap.stamp, None);
    for o in &cap.observations {
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(o.obs.known_at, ts(CAPTURED_AT));
        assert!(o.obs.vintage_id.as_str().starts_with("oecd.c-"));
    }
    assert!(cap.meta.notes.is_empty());
    assert_eq!(
        cap.meta.licence.export_class,
        ExportClass::AttributionRequired
    );
    assert_eq!(cap.meta.unit_mult, Some(0));
    assert_eq!(cap.meta.decimals, Some(2));
}

#[tokio::test]
async fn economic_outlook_projections_by_period() {
    let cap = capture_body(EO, ok_fixture("oecd_eo_mixed.csv"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.observations.len(), 5);
    for o in &cap.observations {
        let year = o.obs.observation_date.year();
        let future = year >= 2026;
        assert_eq!(o.flags.projection, future, "{year}");
        assert_eq!(o.flags.projection_by_period, future, "{year}");
        assert_eq!(o.obs.is_preliminary, future, "{year}");
        assert_eq!(o.flags.raw, "");
    }
    assert_eq!(cap.diagnostics.projection_by_period, 3);
    assert!(cap.meta.notes.contains(&MIXED_HISTORY_PROJECTION));

    let rows: Vec<MacroObservation> = cap.observations.iter().map(|o| o.obs.clone()).collect();
    let picked = select_pit_series(
        &rows,
        &PointInTimeQuery {
            series_id: cap.address.series_id.clone(),
            as_of_date: cap.captured_at,
            start_observation: None,
            end_observation: None,
            include_preliminary: false,
        },
    );
    let years: Vec<i16> = picked.iter().map(|o| o.observation_date.year()).collect();
    assert_eq!(years, vec![2024, 2025]);
}

#[tokio::test]
async fn confidential_status_narrows_the_licence() {
    let cap = capture_body(CLI, ok_fixture("oecd_conf_c.csv"))
        .await
        .unwrap();
    assert_capture_invariants(&cap);
    assert_eq!(cap.diagnostics.confidential, 1);
    assert_eq!(cap.observations.len(), 2);
    assert_eq!(cap.meta.licence.export_class, ExportClass::PersonalUse);
    assert!(cap
        .meta
        .licence
        .restrictions
        .contains(&"oecd.conf_status_restricted"));
}

#[tokio::test]
async fn shape_errors() {
    let err = capture_body(CLI, ok_fixture("oecd_two_series.csv"))
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::NotASingleSeries), "{err:?}");
    let err = capture_body(CLI, ok_fixture("oecd_dim_count.csv"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            MacroIntlError::DimensionCount {
                expected: 9,
                returned: 8
            }
        ),
        "{err:?}"
    );
    let err = capture_body(CLI, ok_fixture("oecd_dup_period.csv"))
        .await
        .unwrap_err();
    assert!(matches!(err, MacroIntlError::Parse { .. }), "{err:?}");
}

#[tokio::test]
async fn lower_case_flow_fails_identity() {
    let input = "OECD:oecd.sdd.stes/dsd_stes@df_cli/USA.M.LI.IX._Z.AA.IX._Z.H";
    let err = capture_body(input, ok_fixture("oecd_flow_case.csv"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MacroIntlError::IdentityMismatch { component: "dataflow", returned, .. }
            if returned == "OECD.SDD.STES:DSD_STES@DF_CLI"),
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
        let err = capture_body(CLI, resp).await.unwrap_err();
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
    t.push(ok_fixture("oecd_cli.csv"));
    let p = provider(g);
    let a = addr(CLI);
    let window = ObsWindow {
        start: Some(date(2026, 1, 1)),
        end: None,
    };
    let (out, logs) = with_captured_logs(p.fetch_capture(&a, window, &[]));
    out.unwrap();
    assert_requests_clean(&t);
    assert_logs_clean(&logs, &t);
}
