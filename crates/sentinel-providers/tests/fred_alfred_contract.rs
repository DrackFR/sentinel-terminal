//! Offline contract tests for FRED / ALFRED (bitemporal) with BYOK redaction.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;

use common::*;
use sentinel_core::{
    select_pit_series, DataHubTopic, DataProvider, PointInTimeQuery, ProviderOutput,
    ProviderRequest, SeriesId,
};
use sentinel_providers::http::{Auth, RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::fred_alfred::chunking::{parse_runs, AlfredRun, OPEN_END};
use sentinel_providers::official::fred_alfred::{
    parse_observations, parse_release_dates, runs_to_observations, FredAlfred, FredReleaseDate,
};

const KEY: &str = "FRED-KEY-0123456789abcdef";

fn request() -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    }
}

fn provider(t: &ScriptedTransport) -> FredAlfred {
    FredAlfred::with_url(
        gateway(t),
        SecretString::new(KEY),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn realtime_window_is_preserved_as_known_at_realtime_end_and_vintage() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let p = provider(&t);
    let q = p.transform_query(&request()).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    // The pure page parser keeps every vintage published by the cutoff (SPEC-0028
    // §4.6.5 dates: next-day start in America/Chicago, not midnight UTC).
    let obs = parse_observations(&raw.pages[0], &raw.query, &p.manifest().id).unwrap();
    // 5 rows: one "." (missing) and one published after the cutoff (2026-12-10) are dropped.
    assert_eq!(obs.len(), 3);

    let first = &obs[0];
    assert_eq!(first.observation_date, date(2026, 9, 1));
    assert_eq!(first.value, 320.0);
    // realtime_start 2026-10-15 => start of 2026-10-16 in Chicago (CDT, UTC-5).
    assert_eq!(first.known_at, ts("2026-10-16T05:00:00Z"));
    // Inclusive ALFRED end 2026-11-12 => start of 2026-11-14 in Chicago (CST, UTC-6),
    // which is the revision's known_at: no overlap, no gap.
    assert_eq!(first.realtime_end, Some(ts("2026-11-14T06:00:00Z")));
    assert_eq!(first.vintage_id.as_str(), "alfred-CPIAUCSL-20261015");

    let revised = &obs[1];
    assert_eq!(revised.value, 320.5);
    assert_eq!(revised.known_at, ts("2026-11-14T06:00:00Z"));
    assert_eq!(revised.realtime_end, None, "9999-12-31 means still current");
    assert_eq!(revised.vintage_id.as_str(), "alfred-CPIAUCSL-20261113");
    assert_ne!(first.vintage_id, revised.vintage_id);

    // The first vintage is only visible inside its window (point-in-time correctness).
    assert!(first.is_visible_as_of(ts("2026-11-01T00:00:00Z")));
    assert!(first.is_visible_as_of(ts("2026-11-13T12:00:00Z")));
    assert!(!first.is_visible_as_of(ts("2026-11-14T06:00:00Z")));
    assert!(revised.is_visible_as_of(ts("2026-12-01T00:00:00Z")));
    assert_eq!(obs[2].value, 321.1);
    assert_eq!(obs[2].observation_date, date(2026, 10, 1));

    // transform_data keeps only what is visible at the request's as_of: the superseded
    // first vintage is gone.
    let ProviderOutput::MacroObservations(visible) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!()
    };
    let values: Vec<f64> = visible.iter().map(|o| o.value).collect();
    assert_eq!(values, [320.5, 321.1]);
}

#[tokio::test(start_paused = true)]
async fn alfred_parameters_are_always_sent_and_the_key_is_a_secret() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let p = provider(&t);
    let q = p.transform_query(&request()).unwrap();
    assert_eq!(q.realtime_start.to_string(), "1776-07-04");
    assert_eq!(
        q.realtime_end.to_string(),
        "2026-12-07",
        "clamped to the as-of cutoff"
    );
    p.extract_raw(&q).await.unwrap();

    let seen = &t.requests()[0];
    let params: HashMap<String, String> = seen
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(params["series_id"], "CPIAUCSL");
    assert_eq!(params["file_type"], "json");
    assert_eq!(params["realtime_start"], "1776-07-04");
    assert_eq!(params["realtime_end"], "2026-12-07");
    assert_eq!(params["output_type"], "1");
    assert_eq!(params["limit"], "100000");
    assert_eq!(params["api_key"], KEY);
    // The credential is carried as a redacted secret, never as plain request data.
    let Auth::Query { name, value } = &seen.auth else {
        panic!("expected query auth")
    };
    assert_eq!(*name, "api_key");
    assert_eq!(format!("{value:?} {value}"), "[REDACTED] [REDACTED]");
    assert!(!format!("{p:?}").contains(KEY));
}

#[tokio::test(start_paused = true)]
async fn pagination_follows_count_until_exhausted() {
    let page = |count: u64, offset: u64, date: &str| {
        format!(
            r#"{{"count":{count},"offset":{offset},"limit":100000,"observations":[{{"realtime_start":"2026-01-02","realtime_end":"9999-12-31","date":"{date}","value":"1.5"}}]}}"#
        )
    };
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(page(100_001, 0, "2020-01-01")));
    t.push(RawResponse::ok(page(100_001, 100_000, "2020-02-01")));
    let p = provider(&t);
    let q = p.transform_query(&request()).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    assert_eq!(raw.pages.len(), 2);
    let offsets: Vec<String> = t
        .requests()
        .iter()
        .map(|r| {
            r.url
                .query_pairs()
                .find(|(k, _)| k == "offset")
                .unwrap()
                .1
                .into_owned()
        })
        .collect();
    assert_eq!(offsets, ["0", "100000"]);
}

#[test]
fn foreign_series_are_rejected() {
    let t = ScriptedTransport::new();
    let p = FredAlfred::new(gateway(&t), SecretString::new(KEY)).unwrap();
    let mut bad = request();
    bad.topic = DataHubTopic::MacroPit(SeriesId::new("bcb.sgs.432").unwrap());
    assert!(p.transform_query(&bad).is_err());
}

#[tokio::test(start_paused = true)]
async fn pit_selection_is_correct_on_both_sides_of_the_vintage_boundary() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let p = provider(&t);
    let q = p.transform_query(&request()).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let obs = parse_observations(&raw.pages[0], &raw.query, &p.manifest().id).unwrap();
    let value_at = |as_of: &str| {
        let query = PointInTimeQuery {
            series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
            as_of_date: ts(as_of),
            start_observation: Some(date(2026, 9, 1)),
            end_observation: Some(date(2026, 9, 1)),
            include_preliminary: true,
        };
        select_pit_series(&obs, &query)
            .first()
            .map(|o| (o.value, o.vintage_id.to_string()))
    };
    // The revision dated 2026-11-13 becomes known at the start of 2026-11-14 in
    // Chicago (06:00Z): until then the first vintage is still the visible one ...
    assert_eq!(value_at("2026-11-12T12:00:00Z").unwrap().0, 320.0);
    assert_eq!(value_at("2026-11-14T05:59:59Z").unwrap().0, 320.0);
    // ... and from that instant the revision is the visible one.
    assert_eq!(value_at("2026-11-14T06:00:00Z").unwrap().0, 320.5);
    assert_eq!(value_at("2026-11-14T12:00:00Z").unwrap().0, 320.5);
    // Before the first vintage was published (2026-10-16T05:00Z) nothing is visible.
    assert!(value_at("2026-10-16T04:59:59Z").is_none());
}

/// Brief PR4 tests: `runs_to_observations` maps `known_at` and exclusive `realtime_end`
/// identically to `parse_observations`, and drops runs from today (whose visibility begins
/// tomorrow in Chicago).
#[test]
fn runs_to_observations_matches_parse_observations_and_drops_today() {
    let body = fixture("fred_cpiaucsl_alfred.json");
    let t = ScriptedTransport::new();
    let p = provider(&t);
    let q = p.transform_query(&request()).unwrap();
    let from_page = parse_observations(&body, &q, &p.manifest().id).unwrap();
    let mut runs = parse_runs(&body).unwrap();
    // Append a run stamped with today's Chicago date (2026-12-07 at 12:00Z = 06:00 CST):
    // its known_at is 2026-12-08T06:00:00Z > captured_at, so it MUST be dropped.
    runs.push(AlfredRun {
        observation_date: date(2026, 11, 1),
        value: 322.0,
        realtime_start: date(2026, 12, 7),
        realtime_end: OPEN_END,
    });
    let from_runs = runs_to_observations(&runs, "CPIAUCSL", q.as_of).unwrap();
    assert_eq!(from_runs, from_page);
    assert!(from_runs.iter().all(|o| o.known_at <= q.as_of));
}

/// Brief PR4 test: `fetch_release_dates` sends `include_release_dates_with_no_data=true`,
/// filters defensively to `[from, to]` and `release_id`, and keeps the key redacted.
#[tokio::test(start_paused = true)]
async fn fetch_release_dates_filters_and_redacts_key() {
    let body = br#"{
        "count": 4,
        "offset": 0,
        "limit": 10000,
        "release_dates": [
            {"release_id": 10, "date": "2026-11-10"},
            {"release_id": 10, "date": "2026-12-10"},
            {"release_id": 10, "date": "2027-01-13"},
            {"release_id": 50, "date": "2026-12-04"}
        ]
    }"#;
    let (count, parsed) = parse_release_dates(body).unwrap();
    assert_eq!(count, 4);
    assert_eq!(
        parsed[1],
        FredReleaseDate {
            release_id: 10,
            date: date(2026, 12, 10)
        }
    );

    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(body.to_vec()));
    let p = provider(&t);
    let dates = p
        .fetch_release_dates(10, date(2026, 12, 1), date(2027, 1, 31))
        .await
        .unwrap();
    assert_eq!(dates, [date(2026, 12, 10), date(2027, 1, 13)]);

    let seen = &t.requests()[0];
    assert_eq!(seen.url.path(), "/fred/release/dates");
    let params: HashMap<String, String> = seen
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(params["release_id"], "10");
    assert_eq!(params["file_type"], "json");
    assert_eq!(params["include_release_dates_with_no_data"], "true");
    assert_eq!(params["realtime_start"], "2026-12-01");
    assert_eq!(params["realtime_end"], "2027-01-31");
    assert_eq!(params["sort_order"], "asc");
    assert!(matches!(
        &seen.auth,
        Auth::Query {
            name: "api_key",
            ..
        }
    ));
    assert!(!format!("{seen:?}").contains(KEY));
}
