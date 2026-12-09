//! SPEC-0028 §4.6.4 ALFRED chunking, run merging and as-of reads (§7 M2).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use jiff::civil::Date;
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::fred_alfred::chunking::{
    alfred_windows, merge_runs, parse_runs, runs_as_of, AlfredRun, MAX_VINTAGES, OBS_LIMIT,
    OPEN_END, VD_LIMIT,
};
use sentinel_providers::official::fred_alfred::FredAlfred;

fn d(s: &str) -> Date {
    s.parse().unwrap()
}

fn vd() -> Vec<Date> {
    ["2020-01-30", "2020-02-27", "2020-03-26", "2020-04-29"]
        .map(d)
        .to_vec()
}

const WINDOW_1: &str = r#"{"count":3,"offset":0,"limit":100000,"observations":[
 {"realtime_start":"2020-01-30","realtime_end":"2020-03-25","date":"2019-07-01","value":"99"},
 {"realtime_start":"2020-01-30","realtime_end":"2020-02-26","date":"2019-10-01","value":"100"},
 {"realtime_start":"2020-02-27","realtime_end":"2020-03-25","date":"2019-10-01","value":"101"}]}"#;

const WINDOW_2: &str = r#"{"count":4,"offset":0,"limit":100000,"observations":[
 {"realtime_start":"2020-03-26","realtime_end":"9999-12-31","date":"2019-07-01","value":"99"},
 {"realtime_start":"2020-03-26","realtime_end":"9999-12-31","date":"2019-10-01","value":"102"},
 {"realtime_start":"2020-03-26","realtime_end":"2020-04-28","date":"2020-01-01","value":"."},
 {"realtime_start":"2020-04-29","realtime_end":"9999-12-31","date":"2020-01-01","value":"105"}]}"#;

#[test]
fn alfred_constants() {
    assert_eq!(MAX_VINTAGES, 1900);
    assert_eq!(OBS_LIMIT, 100_000);
    assert_eq!(VD_LIMIT, 10_000);
}

#[test]
fn alfred_windows_vector() {
    assert_eq!(
        alfred_windows(&vd(), 2).unwrap(),
        [
            (d("2020-01-30"), d("2020-03-25")),
            (d("2020-03-26"), d("9999-12-31"))
        ]
    );
    assert_eq!(
        alfred_windows(&vd(), MAX_VINTAGES).unwrap(),
        [(d("2020-01-30"), OPEN_END)]
    );
    assert!(alfred_windows(&[], 2).unwrap().is_empty());
}

fn merged() -> Vec<AlfredRun> {
    let mut runs = parse_runs(WINDOW_1.as_bytes()).unwrap();
    runs.extend(parse_runs(WINDOW_2.as_bytes()).unwrap());
    merge_runs(runs)
}

fn run(obs: &str, value: f64, start: &str, end: &str) -> AlfredRun {
    AlfredRun {
        observation_date: d(obs),
        value,
        realtime_start: d(start),
        realtime_end: d(end),
    }
}

#[test]
fn merge_runs_vector() {
    assert_eq!(
        merged(),
        [
            run("2019-07-01", 99.0, "2020-01-30", "9999-12-31"),
            run("2019-10-01", 100.0, "2020-01-30", "2020-02-26"),
            run("2019-10-01", 101.0, "2020-02-27", "2020-03-25"),
            run("2019-10-01", 102.0, "2020-03-26", "9999-12-31"),
            run("2020-01-01", 105.0, "2020-04-29", "9999-12-31"),
        ]
    );
    // Not adjacent, or a different value: no merge.
    let gap = merge_runs(vec![
        run("2019-07-01", 99.0, "2020-01-30", "2020-02-26"),
        run("2019-07-01", 99.0, "2020-02-28", "2020-03-25"),
    ]);
    assert_eq!(gap.len(), 2);
}

#[test]
fn alfred_as_of_reads() {
    let runs = merged();
    let cases: [(&str, &[(&str, f64)]); 4] = [
        ("2020-02-01", &[("2019-07-01", 99.0), ("2019-10-01", 100.0)]),
        ("2020-02-26", &[("2019-07-01", 99.0), ("2019-10-01", 100.0)]),
        ("2020-03-01", &[("2019-07-01", 99.0), ("2019-10-01", 101.0)]),
        (
            "2020-05-01",
            &[
                ("2019-07-01", 99.0),
                ("2019-10-01", 102.0),
                ("2020-01-01", 105.0),
            ],
        ),
    ];
    for (as_of, want) in cases {
        let want: Vec<(Date, f64)> = want.iter().map(|(o, v)| (d(o), *v)).collect();
        assert_eq!(runs_as_of(&runs, d(as_of)), want, "as of {as_of}");
    }
}

#[tokio::test(start_paused = true)]
async fn fetch_vintage_runs_windows_and_merges() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(
        r#"{"count":4,"offset":0,"limit":10000,"vintage_dates":["2020-01-30","2020-02-27","2020-03-26","2020-04-29"]}"#,
    ));
    t.push(RawResponse::ok(WINDOW_1));
    t.push(RawResponse::ok(WINDOW_2));
    let p = FredAlfred::with_url(
        gateway(&t),
        SecretString::new("FRED-KEY-0123456789abcdef"),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap();
    let runs = p
        .fetch_vintage_runs("GDP", None, d("2020-06-01"), 2)
        .await
        .unwrap();
    assert_eq!(runs, merged());
    let reqs = t.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[0].url.path().ends_with("/series/vintagedates"));
    let q = |i: usize, k: &str| {
        reqs[i]
            .url
            .query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    assert_eq!(q(1, "realtime_start").as_deref(), Some("2020-01-30"));
    assert_eq!(q(1, "realtime_end").as_deref(), Some("2020-03-25"));
    assert_eq!(q(2, "realtime_start").as_deref(), Some("2020-03-26"));
    // The open last window is clipped to the knowledge cutoff.
    assert_eq!(q(2, "realtime_end").as_deref(), Some("2020-06-01"));
    assert_eq!(q(2, "output_type").as_deref(), Some("1"));
}

#[tokio::test(start_paused = true)]
async fn fetch_vintage_runs_respects_since_and_skips_inverted_range() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(
        r#"{"count":2,"offset":0,"limit":10000,"vintage_dates":["2020-03-26","2020-04-29"]}"#,
    ));
    t.push(RawResponse::ok(WINDOW_2));
    let p = FredAlfred::with_url(
        gateway(&t),
        SecretString::new("FRED-KEY-0123456789abcdef"),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap();
    let runs = p
        .fetch_vintage_runs("GDP", Some(d("2020-03-26")), d("2020-06-01"), 1900)
        .await
        .unwrap();
    assert_eq!(runs.len(), 3);
    let reqs = t.requests();
    assert_eq!(reqs.len(), 2);
    let q = |i: usize, k: &str| {
        reqs[i]
            .url
            .query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    assert_eq!(q(0, "realtime_start").as_deref(), Some("2020-03-26"));
    assert_eq!(q(0, "realtime_end").as_deref(), Some("2020-06-01"));
    // Inverted range makes zero transport calls.
    let empty = p
        .fetch_vintage_runs("GDP", Some(d("2020-06-02")), d("2020-06-01"), 1900)
        .await
        .unwrap();
    assert!(empty.is_empty());
    assert_eq!(t.requests().len(), 2);
}
