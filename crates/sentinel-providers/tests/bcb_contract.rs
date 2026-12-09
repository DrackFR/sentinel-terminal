//! Offline contract tests for BCB SGS / Olinda Focus.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::{
    select_pit_series, DataHubTopic, DataProvider, MacroObservation, PointInTimeQuery,
    ProviderOutput, ProviderRequest, SeriesId,
};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};
use sentinel_providers::official::clock::FixedClock;
use std::sync::Arc;

fn request(series: &str) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(2026, 8, 1)),
        end: Some(date(2026, 12, 7)),
    }
}

const CAPTURE: &str = "2026-12-07T12:00:00Z";

async fn run(
    series: &str,
    fixture_name: &str,
    cfg: BcbConfig,
) -> (Vec<MacroObservation>, ScriptedTransport) {
    run_at(series, fixture_name, cfg, CAPTURE).await
}

async fn run_at(
    series: &str,
    fixture_name: &str,
    cfg: BcbConfig,
    capture: &str,
) -> (Vec<MacroObservation>, ScriptedTransport) {
    // The request cutoff is the capture instant: the query path only returns rows
    // known at or before `as_of` (see `query_path_*` tests for later captures).
    let mut req = request(series);
    req.as_of_date = ts(capture);
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture(fixture_name)));
    let p = Bcb::with_endpoints(
        gateway(&t),
        cfg,
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_clock(Arc::new(FixedClock(ts(capture))));
    let q = p.transform_query(&req).unwrap();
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
    assert_eq!(
        obs[0].known_at,
        ts(CAPTURE),
        "known_at is the capture instant"
    );
    assert!(obs[0]
        .vintage_id
        .as_str()
        .starts_with("bcb-sgs-24363-20261207T120000Z-"));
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
    let (obs, t) = run(
        "bcb.focus.IPCA",
        "bcb_focus_ipca.json",
        BcbConfig::default(),
    )
    .await;
    assert_eq!(obs.len(), 2, "null Mediana is skipped");
    assert_eq!(obs[0].observation_date, date(2026, 12, 1));
    assert_eq!(
        obs[0].known_at,
        ts(CAPTURE),
        "first-capture instant, not the survey date"
    );
    assert_eq!(obs[1].observation_date, date(2027, 1, 1));
    assert!(obs[0]
        .vintage_id
        .as_str()
        .starts_with("bcb-focus-IPCA-20261207T120000Z-"));
    assert_ne!(obs[0].vintage_id, obs[1].vintage_id);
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

fn pit(as_of: &str) -> PointInTimeQuery {
    PointInTimeQuery {
        series_id: SeriesId::new("bcb.sgs.24363").unwrap(),
        as_of_date: ts(as_of),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    }
}

#[tokio::test(start_paused = true)]
async fn historical_cutoff_before_first_capture_returns_nothing() {
    let (obs, _) = run("bcb.sgs.24363", "bcb_sgs_24363.json", BcbConfig::default()).await;
    // Request as_of is 2026-12-07T12:00Z; a backfill captured *now* must stay invisible
    // to a point-in-time query that predates the capture.
    assert!(select_pit_series(&obs, &pit("2026-06-30T00:00:00Z")).is_empty());
    assert!(select_pit_series(&obs, &pit("2026-12-07T11:59:59Z")).is_empty());
    assert_eq!(select_pit_series(&obs, &pit(CAPTURE)).len(), 4);
}

#[tokio::test(start_paused = true)]
async fn same_day_revisions_get_distinct_vintages() {
    // Same series, same capture day, value revised between two captures.
    let (first, _) = run_at(
        "bcb.sgs.24363",
        "bcb_sgs_24363.json",
        BcbConfig::default(),
        "2026-12-07T12:00:00Z",
    )
    .await;
    let (second, _) = run_at(
        "bcb.sgs.24363",
        "bcb_sgs_24363.json",
        BcbConfig::default(),
        "2026-12-07T18:00:00Z",
    )
    .await;
    assert_eq!(first[0].value, second[0].value);
    assert_ne!(
        first[0].vintage_id, second[0].vintage_id,
        "different capture instants"
    );
    // Same instant but a revised value (hash of the canonical value differs).
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(
        br#"[{"data":"01/09/2026","valor":"140.15"}]"#.to_vec(),
    ));
    t.push(RawResponse::ok(
        br#"[{"data":"01/09/2026","valor":"140.16"}]"#.to_vec(),
    ));
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_clock(Arc::new(FixedClock(ts(CAPTURE))));
    let q = p.transform_query(&request("bcb.sgs.24363")).unwrap();
    let a = p.parse_payload(&p.extract_raw(&q).await.unwrap()).unwrap();
    let b = p.parse_payload(&p.extract_raw(&q).await.unwrap()).unwrap();
    assert_ne!(a[0].vintage_id, b[0].vintage_id);
}

#[tokio::test(start_paused = true)]
async fn preliminary_month_is_evaluated_in_sao_paulo_not_utc() {
    let body = br#"[{"data":"01/01/2024","valor":"1.0"},{"data":"01/02/2024","valor":"2.0"}]"#;
    let flags = |capture: &'static str| async move {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok(body.to_vec()));
        let p = Bcb::with_endpoints(
            gateway(&t),
            BcbConfig::default(),
            "https://example.invalid/sgs",
            "https://example.invalid/focus",
        )
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(capture))));
        let mut req = request("bcb.sgs.24363");
        req.start = Some(date(2024, 1, 1));
        req.end = Some(date(2024, 2, 1));
        let q = p.transform_query(&req).unwrap();
        let raw = p.extract_raw(&q).await.unwrap();
        p.parse_payload(&raw)
            .unwrap()
            .iter()
            .map(|o| o.is_preliminary)
            .collect::<Vec<_>>()
    };
    // 2024-02-01T01:00Z is still 2024-01-31 22:00 in Sao Paulo: January is unfinished.
    assert_eq!(flags("2024-02-01T01:00:00Z").await, [true, true]);
    // 2024-02-01T03:00Z = 00:00 in Sao Paulo: January is final, February in progress.
    assert_eq!(flags("2024-02-01T03:00:00Z").await, [false, true]);
}

/// The PUBLIC `DataProvider` (TET) entrypoint only: transform_query -> extract_raw ->
/// transform_data, with the request cutoff `as_of` and the capture clock `capture`.
async fn query_path(
    series: &str,
    body: Vec<u8>,
    as_of: &str,
    capture: &str,
) -> Vec<MacroObservation> {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(body));
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_clock(Arc::new(FixedClock(ts(capture))));
    let mut req = request(series);
    req.as_of_date = ts(as_of);
    let q = p.transform_query(&req).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!("expected macro observations");
    };
    assert!(
        obs.iter().all(|o| o.known_at <= ts(as_of)),
        "a row known after the cutoff leaked through the query path"
    );
    obs
}

#[tokio::test(start_paused = true)]
async fn query_path_never_returns_rows_known_after_the_request_cutoff() {
    let sgs = || fixture("bcb_sgs_24363.json");
    // Reviewer probe: captured one second after the cutoff -> 4 rows used to leak.
    assert!(
        query_path("bcb.sgs.24363", sgs(), CAPTURE, "2026-12-07T12:00:01Z")
            .await
            .is_empty()
    );
    // Cutoff before the first capture: empty.
    assert!(
        query_path("bcb.sgs.24363", sgs(), "2026-06-30T00:00:00Z", CAPTURE)
            .await
            .is_empty()
    );
    // Olinda Focus goes through the same cutoff.
    let focus = fixture("bcb_focus_ipca.json");
    assert!(query_path(
        "bcb.focus.IPCA",
        focus.clone(),
        "2026-12-07T11:59:59Z",
        CAPTURE
    )
    .await
    .is_empty());
    assert_eq!(
        query_path("bcb.focus.IPCA", focus, CAPTURE, CAPTURE)
            .await
            .len(),
        2
    );
    // Captured at (or before) the cutoff: visible, `known_at == as_of` is inclusive.
    let visible = query_path("bcb.sgs.24363", sgs(), CAPTURE, CAPTURE).await;
    assert_eq!(visible.len(), 4);
    let later = query_path("bcb.sgs.24363", sgs(), "2026-12-08T00:00:00Z", CAPTURE).await;
    assert_eq!(later.len(), 4);
    assert!(
        later.iter().all(|o| o.known_at == ts(CAPTURE)),
        "capture stamps unchanged"
    );
}

#[tokio::test(start_paused = true)]
async fn ingestion_path_keeps_every_capture_stamped_row() {
    // `parse_payload` (ingestion) is not a point-in-time answer: it keeps all rows,
    // stamped with the capture instant, whatever the request cutoff.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("bcb_sgs_24363.json")));
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_clock(Arc::new(FixedClock(ts("2026-12-07T15:00:00Z"))));
    let q = p.transform_query(&request("bcb.sgs.24363")).unwrap(); // as_of 12:00Z
    let rows = p.parse_payload(&p.extract_raw(&q).await.unwrap()).unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .all(|o| o.known_at == ts("2026-12-07T15:00:00Z")));
}

// ------------------------------------------- vertical slice 3: reference-pinned Focus ids

async fn focus_pinned(series: &str, capture: &str) -> (Vec<MacroObservation>, ScriptedTransport) {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("bcb_focus_anuais_pib_2027.json")));
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_olinda_base("https://example.invalid/olinda")
    .with_clock(Arc::new(FixedClock(ts(capture))));
    let mut req = request(series);
    req.as_of_date = ts(capture);
    let q = p.transform_query(&req).unwrap();
    let obs = p.parse_payload(&p.extract_raw(&q).await.unwrap()).unwrap();
    (obs, t)
}

/// Brief PR2 test: two surveys for the same reference year give two observation dates
/// (the survey dates), and the point-in-time latest equals the newest survey.
#[tokio::test(start_paused = true)]
async fn focus_pinned_annual_surveys_are_distinct_observations() {
    let (obs, t) = focus_pinned("bcb.focus.anuais.PIB_Total.2027", CAPTURE).await;
    let rows: Vec<(String, f64)> = obs
        .iter()
        .map(|o| (o.observation_date.to_string(), o.value))
        .collect();
    // The null median (2026-12-03) is skipped; each survey is its own observation.
    assert_eq!(
        rows,
        [("2026-11-27".into(), 1.8), ("2026-12-04".into(), 1.75)]
    );
    assert!(obs.iter().all(|o| o.known_at == ts(CAPTURE)));
    assert!(obs.iter().all(|o| o
        .vintage_id
        .as_str()
        .starts_with("bcb-focus-anuais-PIB_Total-2027-20261207T120000Z-")));
    let query = PointInTimeQuery {
        series_id: SeriesId::new("bcb.focus.anuais.PIB_Total.2027").unwrap(),
        as_of_date: ts(CAPTURE),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let pit = select_pit_series(&obs, &query);
    assert_eq!(pit.len(), 2);
    let latest = pit.last().unwrap();
    assert_eq!(latest.observation_date, date(2026, 12, 4));
    assert_eq!(latest.value, 1.75);

    // The request: the annual entity, the Olinda name of the token, the pinned year, and
    // `%20` (never `+`) for spaces, which Olinda requires.
    let url = &t.requests()[0].url;
    assert_eq!(
        url.path(),
        "/olinda/Expectativas/versao/v1/odata/ExpectativasMercadoAnuais"
    );
    let raw_query = url.query().unwrap();
    assert!(!raw_query.contains('+'), "{raw_query}");
    assert!(raw_query.contains("%20"), "{raw_query}");
    let filter: String = url
        .query_pairs()
        .find(|(k, _)| k == "$filter")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    assert_eq!(
        filter,
        "Indicador eq 'PIB Total' and baseCalculo eq 0 and DataReferencia eq '2027' \
         and Data ge '2026-08-01' and Data le '2026-12-07'"
    );
}

/// A row for another reference year under a pinned id is a parse error, never relabelled.
#[tokio::test(start_paused = true)]
async fn focus_pinned_rejects_a_foreign_reference_year() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(
        br#"{"value":[{"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"2028","Mediana":3.5,"baseCalculo":0}]}"#
            .to_vec(),
    ));
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_clock(Arc::new(FixedClock(ts(CAPTURE))));
    let q = p
        .transform_query(&request("bcb.focus.anuais.IPCA.2027"))
        .unwrap();
    let err = p
        .parse_payload(&p.extract_raw(&q).await.unwrap())
        .unwrap_err();
    assert!(err.to_string().contains("DataReferencia"), "{err}");
}
