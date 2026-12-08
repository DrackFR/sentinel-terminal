//! Offline contract tests for IBGE SIDRA / Agregados v3.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, ProviderOutput, ProviderRequest, SeriesId};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::official::ibge::{
    parse_period, periods_between, plan_chunks, Ibge, Periodicity, VALUE_CAP,
};
use std::sync::Arc;

fn request(series: &str, start: (i16, i8), end: (i16, i8)) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(start.0, start.1, 1)),
        end: Some(date(end.0, end.1, 1)),
    }
}

#[test]
fn aaaamm_codes_become_civil_dates() {
    assert_eq!(
        parse_period("202511", Periodicity::Monthly).unwrap(),
        date(2025, 11, 1)
    );
    assert_eq!(
        parse_period("202603", Periodicity::Quarterly).unwrap(),
        date(2026, 7, 1)
    );
    for bad in ["2025", "20251", "202513", "2025-1", "abcdef", "202500"] {
        assert!(parse_period(bad, Periodicity::Monthly).is_err(), "{bad}");
    }
    assert!(parse_period("202605", Periodicity::Quarterly).is_err());
}

#[test]
fn period_enumeration_crosses_year_boundaries() {
    let p = periods_between(date(2025, 11, 1), date(2026, 2, 1), Periodicity::Monthly).unwrap();
    assert_eq!(p, ["202511", "202512", "202601", "202602"]);
    let q = periods_between(date(2026, 1, 1), date(2026, 12, 1), Periodicity::Quarterly).unwrap();
    assert_eq!(q, ["202601", "202602", "202603", "202604"]);
}

#[test]
fn requests_are_chunked_strictly_below_the_100k_value_cap() {
    // 3,000 months x 40 variables x 3 localities = 360,000 values > 100,000.
    let periods: Vec<String> = (0..3000)
        .map(|i| format!("{:04}{:02}", 1800 + i / 12, i % 12 + 1))
        .collect();
    let (vars, locs) = (40, 3);
    let chunks = plan_chunks(&periods, vars, locs, VALUE_CAP).unwrap();
    assert!(chunks.len() >= 4, "{} chunks", chunks.len());
    // Re-expand each chunk and verify the bound and full coverage without overlap.
    let mut covered = 0usize;
    let mut cursor = 0usize;
    for (first, last) in &chunks {
        let start = periods.iter().position(|p| p == first).unwrap();
        let end = periods.iter().position(|p| p == last).unwrap();
        assert_eq!(start, cursor, "chunks must be contiguous");
        let n = end - start + 1;
        assert!(
            n * vars * locs < VALUE_CAP,
            "chunk of {n} periods yields {} values",
            n * vars * locs
        );
        covered += n;
        cursor = end + 1;
    }
    assert_eq!(covered, periods.len());
    // Exactly at the boundary: 99,999 values is allowed, 100,000 is not.
    let one: Vec<String> = vec!["202601".into()];
    assert!(plan_chunks(&one, 99_999, 1, VALUE_CAP).is_ok());
    assert!(plan_chunks(&one, 100_000, 1, VALUE_CAP).is_err());
}

#[tokio::test(start_paused = true)]
async fn ipca_payload_parses_and_skips_suppressed_values() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("ibge_ipca_7060.json")));
    let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados/")
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts("2026-12-07T12:00:00Z"))));
    let q = p
        .transform_query(&request("ibge.sidra.7060.63", (2025, 10), (2026, 1)))
        .unwrap();
    assert_eq!(q.chunks, [("202510".to_owned(), "202601".to_owned())]);
    let raw = p.extract_raw(&q).await.unwrap();
    let url = t.requests()[0].url.clone();
    assert_eq!(
        url.path(),
        "/agregados/7060/periodos/202510-202601/variaveis/63"
    );
    let loc: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(loc, [("localidades".to_owned(), "N1[all]".to_owned())]);
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!()
    };
    // "..", "-" are not numbers.
    assert_eq!(obs.len(), 2);
    assert_eq!(obs[0].observation_date, date(2025, 10, 1));
    assert_eq!(obs[0].value, 0.16);
    assert_eq!(obs[1].observation_date, date(2025, 11, 1));
    assert_eq!(obs[1].known_at, ts("2026-12-07T12:00:00Z"));
    assert!(obs[1]
        .vintage_id
        .as_str()
        .starts_with("ibge-7060-63-20261207T120000Z-"));
    assert!(obs
        .iter()
        .all(|o| !o.is_preliminary && o.realtime_end.is_none()));
}

#[tokio::test(start_paused = true)]
async fn gdp_uses_quarterly_codes() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("ibge_gdp_5932.json")));
    // Fixed capture clock at the request cutoff (the query path drops rows known later).
    let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados")
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts("2026-12-07T12:00:00Z"))));
    let q = p
        .transform_query(&request("ibge.sidra.5932.6564", (2026, 1), (2026, 12)))
        .unwrap();
    assert_eq!(q.chunks, [("202601".to_owned(), "202604".to_owned())]);
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!()
    };
    assert_eq!(obs[0].observation_date, date(2026, 4, 1)); // 202602 = Q2
    assert_eq!(obs[1].observation_date, date(2026, 7, 1)); // 202603 = Q3
}

#[tokio::test(start_paused = true)]
async fn long_monthly_history_fits_a_single_call() {
    // Monthly table from 1994: a single chunk (one variable, one locality).
    let t = ScriptedTransport::new();
    let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados").unwrap();
    let q = p
        .transform_query(&request("ibge.sidra.7060.63", (1994, 1), (2026, 12)))
        .unwrap();
    assert_eq!(q.chunks.len(), 1);
    assert_eq!(q.chunks[0], ("199401".to_owned(), "202612".to_owned()));
}

#[test]
fn unknown_series_are_rejected() {
    let t = ScriptedTransport::new();
    let p = Ibge::new(gateway(&t)).unwrap();
    assert!(p
        .transform_query(&request("ibge.sidra.x.1", (2025, 1), (2025, 2)))
        .is_err());
    assert!(p
        .transform_query(&request("bcb.sgs.432", (2025, 1), (2025, 2)))
        .is_err());
}

async fn capture(clock: &str, body: &str) -> Vec<sentinel_core::MacroObservation> {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(body.as_bytes().to_vec()));
    let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados")
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(clock))));
    let q = p
        .transform_query(&request("ibge.sidra.7060.63", (2025, 10), (2025, 10)))
        .unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    p.parse_payload(&raw).unwrap()
}

fn body(v: &str) -> String {
    format!(r#"[{{"id":"63","resultados":[{{"series":[{{"serie":{{"202510":"{v}"}}}}]}}]}}]"#)
}

#[tokio::test(start_paused = true)]
async fn backfill_is_invisible_before_first_capture() {
    let obs = capture("2026-12-07T12:00:00Z", &body("0.16")).await;
    let q = |as_of: &str| sentinel_core::PointInTimeQuery {
        series_id: SeriesId::new("ibge.sidra.7060.63").unwrap(),
        as_of_date: ts(as_of),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    assert!(sentinel_core::select_pit_series(&obs, &q("2025-11-30T00:00:00Z")).is_empty());
    assert_eq!(
        sentinel_core::select_pit_series(&obs, &q("2026-12-07T12:00:00Z")).len(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn same_day_revisions_get_distinct_vintages() {
    let a = capture("2026-12-07T12:00:00Z", &body("0.16")).await;
    let b = capture("2026-12-07T12:00:00Z", &body("0.17")).await; // same instant, revised value
    let c = capture("2026-12-07T20:00:00Z", &body("0.16")).await; // same value, later capture
    assert_ne!(a[0].vintage_id, b[0].vintage_id);
    assert_ne!(a[0].vintage_id, c[0].vintage_id);
}

/// The PUBLIC `DataProvider` (TET) entrypoint only, with request cutoff `as_of` and
/// capture clock `capture`.
async fn query_path(as_of: &str, capture: &str) -> Vec<sentinel_core::MacroObservation> {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(body("0.16").into_bytes()));
    let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados")
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(capture))));
    let mut req = request("ibge.sidra.7060.63", (2025, 10), (2025, 10));
    req.as_of_date = ts(as_of);
    let q = p.transform_query(&req).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!("expected macro observations")
    };
    assert!(
        obs.iter().all(|o| o.known_at <= ts(as_of)),
        "a row known after the cutoff leaked through the query path"
    );
    obs
}

#[tokio::test(start_paused = true)]
async fn query_path_never_returns_rows_known_after_the_request_cutoff() {
    // Reviewer probe: captured after the cutoff -> 1 row used to leak.
    assert!(query_path("2026-12-07T12:00:00Z", "2026-12-07T12:00:01Z")
        .await
        .is_empty());
    // Cutoff before the first capture: empty.
    assert!(query_path("2025-11-30T00:00:00Z", "2026-12-07T12:00:00Z")
        .await
        .is_empty());
    // Captured at the cutoff: visible (inclusive), stamp unchanged.
    let obs = query_path("2026-12-07T12:00:00Z", "2026-12-07T12:00:00Z").await;
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].known_at, ts("2026-12-07T12:00:00Z"));
}
