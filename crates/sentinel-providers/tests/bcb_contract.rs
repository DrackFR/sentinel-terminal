//! Offline contract tests for BCB SGS / Olinda Focus.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::{
    DataHubTopic, DataProvider, MacroObservation, ProviderOutput, ProviderRequest, SeriesId,
};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};

fn request(series: &str) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(2026, 8, 1)),
        end: Some(date(2026, 12, 7)),
    }
}

async fn run(
    series: &str,
    fixture_name: &str,
    cfg: BcbConfig,
) -> (Vec<MacroObservation>, ScriptedTransport) {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture(fixture_name)));
    let p = Bcb::with_endpoints(
        gateway(&t),
        cfg,
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap();
    let q = p.transform_query(&request(series)).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!("expected macro observations");
    };
    (obs, t)
}

#[tokio::test(start_paused = true)]
async fn current_unfinished_month_is_flagged_preliminary() {
    let (obs, t) = run("bcb.sgs.24363", "bcb_sgs_24363.json", BcbConfig::default()).await;
    // Empty `valor` (2026-08) is skipped.
    assert_eq!(obs.len(), 4);
    let flags: Vec<(String, bool)> = obs
        .iter()
        .map(|o| (o.observation_date.to_string(), o.is_preliminary))
        .collect();
    assert_eq!(
        flags,
        [
            ("2026-09-01".into(), false),
            ("2026-10-01".into(), false),
            ("2026-11-01".into(), false),
            ("2026-12-01".into(), true), // December 2026 is still in progress on 2026-12-07
        ]
    );
    assert_eq!(obs[3].value, 141.40);
    assert_eq!(obs[0].known_at, ts("2026-12-07T12:00:00Z"));
    assert_eq!(obs[0].vintage_id.as_str(), "bcb-sgs-24363-20261207");
    assert_eq!(obs[0].source_provider.as_str(), "bcb");

    let url = t.requests()[0].url.clone();
    assert_eq!(url.path(), "/sgs.24363/dados");
    let q: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    assert!(q.contains(&("formato".into(), "json".into())));
    assert!(q.contains(&("dataInicial".into(), "01/08/2026".into())));
    assert!(q.contains(&("dataFinal".into(), "07/12/2026".into())));
}

#[tokio::test(start_paused = true)]
async fn preliminary_months_can_be_filtered_instead_of_flagged() {
    let (obs, _) = run(
        "bcb.sgs.24363",
        "bcb_sgs_24363.json",
        BcbConfig {
            drop_preliminary: true,
        },
    )
    .await;
    assert_eq!(obs.len(), 3);
    assert!(obs.iter().all(|o| !o.is_preliminary));
}

#[tokio::test(start_paused = true)]
async fn daily_series_are_never_preliminary() {
    let (obs, _) = run("bcb.sgs.432", "bcb_sgs_432.json", BcbConfig::default()).await;
    assert_eq!(obs.len(), 2);
    assert!(obs.iter().all(|o| !o.is_preliminary));
    assert_eq!(obs[1].value, 14.75);
}

#[tokio::test(start_paused = true)]
async fn focus_maps_survey_date_to_known_at_and_reference_period_to_observation() {
    let (obs, t) = run("bcb.focus.IPCA", "bcb_focus_ipca.json", BcbConfig::default()).await;
    assert_eq!(obs.len(), 2, "null Mediana is skipped");
    assert_eq!(obs[0].observation_date, date(2026, 12, 1));
    assert_eq!(obs[0].known_at, ts("2026-12-04T00:00:00Z"));
    assert_eq!(obs[1].observation_date, date(2027, 1, 1));
    assert_eq!(obs[0].vintage_id.as_str(), "bcb-focus-IPCA-20261204");
    let filter = t.requests()[0]
        .url
        .query_pairs()
        .find(|(k, _)| k == "$filter")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    assert!(filter.starts_with("Indicador eq 'IPCA'"));
}

#[test]
fn unknown_series_and_bad_windows_are_errors() {
    let t = ScriptedTransport::new();
    let p = Bcb::new(gateway(&t), BcbConfig::default()).unwrap();
    assert!(p.transform_query(&request("bcb.sgs.999999")).is_err());
    assert!(p.transform_query(&request("fred.CPIAUCSL")).is_err());
    let mut bad = request("bcb.sgs.432");
    bad.start = Some(date(2027, 1, 1));
    assert!(p.transform_query(&bad).is_err());
}
