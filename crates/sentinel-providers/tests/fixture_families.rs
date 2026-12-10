//! SPEC-0028 M3 (§4.8): synthetic fixture families parsed by the providers' real
//! parsers, the `FAMILIES.toml` / `FIXTURES.toml` inventories, and the Amendment A3
//! carve-out tests on a tempdir tree.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
mod fixture_support;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use common::*;
use fixture_support::*;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::{DataHubTopic, DataProvider, Figi, ProviderOutput, ProviderRequest, SeriesId};
use sentinel_providers::brapi::{Brapi, BrapiConfig, BrapiInterval};
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::b3_cotahist::parser::for_each_quote;
use sentinel_providers::official::bcb::{
    parse_ptax, parse_selic_auctions, Bcb, BcbConfig, Currency, PtaxBulletin,
};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::official::fred_alfred::chunking::{parse_runs, OPEN_END};
use sentinel_providers::official::fred_alfred::FredAlfred;
use sentinel_providers::official::ibge::{parse_calendar_page, Ibge};
use sentinel_providers::vintage::{apply_deltas, open_segments, Capture};
use sentinel_providers::{fold_capture, SegmentDelta};
use serde::Deserialize;

/// `(observation_date, value, is_preliminary)`, the `fold_capture` row shape.
type Row = (Date, Option<f64>, bool);

/// First capture (success) and recapture (revision).
const T1: &str = "2026-12-07T12:00:00Z";
const T2: &str = "2026-12-10T12:00:00Z";

/// The ten ported / extended family directories of §7 M3.
const FAMILY_DIRS: [&str; 10] = [
    "bcb/sgs",
    "bcb/ptax",
    "bcb/focus",
    "bcb/selic_auctions",
    "fred/series",
    "fred/alfred",
    "ibge/sidra",
    "ibge/calendario",
    "brapi",
    "b3_cotahist",
];

fn ext(dir: &str) -> &'static str {
    if dir == "b3_cotahist" {
        "txt"
    } else {
        "json"
    }
}

fn macro_request(series: &str, start: Date, end: Date, capture: &str) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts(capture),
        start: Some(start),
        end: Some(end),
    }
}

fn macro_rows(out: ProviderOutput) -> Vec<Row> {
    let ProviderOutput::MacroObservations(obs) = out else {
        panic!("expected macro observations");
    };
    obs.iter()
        .map(|o| (o.observation_date, Some(o.value), o.is_preliminary))
        .collect()
}

fn utc_date(t: Timestamp) -> Date {
    t.to_zoned_datetime(TimeZone::UTC).date()
}

/// Runs one response through the family's real provider path. Errors are rendered
/// with `Display` (TET errors arrive as `CoreError::Provider` wrapping the mapped
/// `ProviderError`).
async fn run(dir: &str, resp: RawResponse, capture: &str) -> Result<Vec<Row>, String> {
    let t = ScriptedTransport::new();
    t.push(resp.clone());
    let clock = Arc::new(FixedClock(ts(capture)));
    let bcb = || {
        Bcb::with_endpoints(
            gateway(&t),
            BcbConfig::default(),
            "https://example.invalid/sgs",
            "https://example.invalid/focus",
        )
        .unwrap()
        .with_olinda_base("https://example.invalid/olinda")
        .with_clock(clock.clone())
    };
    let status_ok = resp.status == 200;
    match dir {
        "bcb/sgs" | "bcb/focus" => {
            let series = if dir == "bcb/sgs" {
                "bcb.sgs.432"
            } else {
                "bcb.focus.IPCA"
            };
            let p = bcb();
            let req = macro_request(series, date(2026, 8, 1), date(2026, 12, 31), capture);
            let q = p.transform_query(&req).map_err(|e| e.to_string())?;
            let raw = p.extract_raw(&q).await.map_err(|e| e.to_string())?;
            let out = p
                .transform_data(raw, &StubResolver::default())
                .map_err(|e| e.to_string())?;
            Ok(macro_rows(out))
        }
        "bcb/ptax" => {
            let quotes = if status_ok {
                parse_ptax(Currency::Usd, &resp.body)
            } else {
                bcb()
                    .fetch_ptax(Currency::Usd, date(2026, 10, 27), date(2026, 10, 28), false)
                    .await
            }
            .map_err(|e| e.to_string())?;
            Ok(quotes
                .iter()
                .filter(|q| q.bulletin == PtaxBulletin::Close)
                .map(|q| (utc_date(q.quoted_at), Some(q.bid), false))
                .collect())
        }
        "bcb/selic_auctions" => {
            let rows = if status_ok {
                parse_selic_auctions(&resp.body)
            } else {
                bcb()
                    .fetch_selic_auctions(date(2026, 11, 1), date(2026, 11, 30))
                    .await
            }
            .map_err(|e| e.to_string())?;
            Ok(rows
                .iter()
                .map(|r| (r.movement_date, r.avg_rate, false))
                .collect())
        }
        "fred/series" => {
            let p = FredAlfred::with_url(
                gateway(&t),
                SecretString::new("FRED-KEY-0123456789abcdef"),
                "https://example.invalid/fred/series/observations",
            )
            .unwrap();
            let req = ProviderRequest {
                topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
                as_of_date: ts(capture),
                start: None,
                end: None,
            };
            let q = p.transform_query(&req).map_err(|e| e.to_string())?;
            let raw = p.extract_raw(&q).await.map_err(|e| e.to_string())?;
            let out = p
                .transform_data(raw, &StubResolver::default())
                .map_err(|e| e.to_string())?;
            Ok(macro_rows(out))
        }
        "fred/alfred" => {
            let runs = if status_ok {
                parse_runs(&resp.body)
            } else {
                FredAlfred::with_url(
                    gateway(&t),
                    SecretString::new("FRED-KEY-0123456789abcdef"),
                    "https://example.invalid/fred/series/observations",
                )
                .unwrap()
                .fetch_vintage_runs("CPIAUCSL", None, date(2026, 12, 7), 2000)
                .await
            }
            .map_err(|e| e.to_string())?;
            // One capture of the current values: the open-ended runs.
            Ok(runs
                .iter()
                .filter(|r| r.realtime_end == OPEN_END)
                .map(|r| (r.observation_date, Some(r.value), false))
                .collect())
        }
        "ibge/sidra" => {
            let p = Ibge::with_base_url(gateway(&t), "https://example.invalid/agregados")
                .unwrap()
                .with_clock(clock.clone());
            let req = macro_request(
                "ibge.sidra.7060.63",
                date(2026, 8, 1),
                date(2026, 10, 1),
                capture,
            );
            let q = p.transform_query(&req).map_err(|e| e.to_string())?;
            let raw = p.extract_raw(&q).await.map_err(|e| e.to_string())?;
            let out = p
                .transform_data(raw, &StubResolver::default())
                .map_err(|e| e.to_string())?;
            Ok(macro_rows(out))
        }
        "ibge/calendario" => {
            let releases = if status_ok {
                parse_calendar_page(&resp.body).map(|(rows, _)| rows)
            } else {
                Ibge::new(gateway(&t))
                    .unwrap()
                    .with_calendar_url("https://example.invalid/calendario")
                    .fetch_release_calendar(date(2026, 12, 1), date(2026, 12, 31))
                    .await
            }
            .map_err(|e| e.to_string())?;
            // A release is identified by its reference month; its value is the instant.
            Ok(releases
                .iter()
                .map(|r| {
                    let month = r.ref_start.1.unwrap_or(1);
                    (
                        date(r.ref_start.0, month, 1),
                        Some(r.released_at.as_second() as f64),
                        false,
                    )
                })
                .collect())
        }
        "brapi" => {
            let figi = Figi::parse(FIGI_PETR4).unwrap();
            let mut symbols = HashMap::new();
            symbols.insert(figi.clone(), "PETR4".to_owned());
            let p = Brapi::new(
                gateway(&t),
                SecretString::new("BRAPI-TOKEN-synthetic"),
                BrapiConfig {
                    base_url: "https://example.invalid/api/quote".into(),
                    interval: BrapiInterval::Day1,
                    monthly_budget: 500_000,
                },
                symbols,
            )
            .unwrap()
            .with_clock(clock.clone());
            let req = ProviderRequest {
                topic: DataHubTopic::MarketQuote(figi),
                as_of_date: ts(capture),
                start: None,
                end: None,
            };
            let resolver = StubResolver::default().with("brapi", "PETR4", FIGI_PETR4);
            let out = p.fetch(&req, &resolver).await.map_err(|e| e.to_string())?;
            Ok(out
                .bars
                .iter()
                .map(|b| {
                    let at = Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).unwrap();
                    (utc_date(at), Some(b.close), false)
                })
                .collect())
        }
        "b3_cotahist" => {
            let body = if status_ok {
                resp.body.clone()
            } else {
                let gw = gateway(&t);
                let req = sentinel_providers::http::GatewayRequest::new(
                    "b3_cotahist",
                    "https://example.invalid/cotahist/COTAHIST_D07122026.ZIP",
                )
                .unwrap();
                gw.get(&req).await.map_err(|e| e.to_string())?.body
            };
            let mut rows = Vec::new();
            for_each_quote(body.as_slice(), |q| {
                let day = date(q.year as i16, q.month as i8, q.day as i8);
                rows.push((day, Some(q.close), false));
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            Ok(rows)
        }
        other => panic!("unknown family `{other}`"),
    }
}

fn file(dir: &str, case: &str) -> Vec<u8> {
    fixture(&format!("{dir}/{case}.{}", ext(dir)))
}

fn inventory() -> Vec<FixtureRow> {
    let text = std::fs::read_to_string(fixtures_root().join("FIXTURES.toml")).unwrap();
    parse_inventory(&text).unwrap()
}

fn error_status(dir: &str) -> u16 {
    let path = format!("{dir}/error.{}", ext(dir));
    inventory()
        .into_iter()
        .find(|r| r.path == path)
        .unwrap_or_else(|| panic!("no FIXTURES.toml row for {path}"))
        .status
}

fn capture<'a>(at: &str, rows: &'a [Row], none: &'a dyn Fn(Date) -> Option<Timestamp>) -> Capture<'a> {
    Capture {
        series_id: "fixture.family",
        vintage_prefix: "fixture",
        captured_at: ts(at),
        rows,
        official_known_at: none,
    }
}

/// success → empty → revision → error for one family (§4.8.3 table).
async fn check_family(dir: &str) {
    // success: Ok, non-empty.
    let success = run(dir, RawResponse::ok(file(dir, "success")), T1)
        .await
        .unwrap_or_else(|e| panic!("{dir} success: {e}"));
    assert!(!success.is_empty(), "{dir}: success parsed empty");
    let dates: BTreeSet<Date> = success.iter().map(|r| r.0).collect();
    assert_eq!(dates.len(), success.len(), "{dir}: one row per date");

    // empty: Ok, empty.
    let empty = run(dir, RawResponse::ok(file(dir, "empty")), T1)
        .await
        .unwrap_or_else(|e| panic!("{dir} empty: {e}"));
    assert!(empty.is_empty(), "{dir}: empty parsed {empty:?}");

    // revision: Ok; a value differs; fold_capture emits Close + New for it.
    let revision = run(dir, RawResponse::ok(file(dir, "revision")), T2)
        .await
        .unwrap_or_else(|e| panic!("{dir} revision: {e}"));
    let changed: Vec<Date> = revision
        .iter()
        .filter(|r| {
            success
                .iter()
                .any(|s| s.0 == r.0 && s.1.is_some() && r.1.is_some() && s.1 != r.1)
        })
        .map(|r| r.0)
        .collect();
    assert!(!changed.is_empty(), "{dir}: revision changes no value");
    let none = |_: Date| None;
    let mut segments = Vec::new();
    apply_deltas(&mut segments, &fold_capture(&[], &capture(T1, &success, &none)));
    let deltas = fold_capture(&open_segments(&segments), &capture(T2, &revision, &none));
    for day in &changed {
        let closed = deltas.iter().any(
            |d| matches!(d, SegmentDelta::Close { observation_date, .. } if observation_date == day),
        );
        let opened = deltas
            .iter()
            .any(|d| matches!(d, SegmentDelta::New(s) if s.observation_date == *day));
        assert!(closed && opened, "{dir} {day}: expected Close + New, got {deltas:?}");
    }

    // error: the upstream status maps to `ProviderError::Status`; served as a 200, the
    // error body is refused by the parser (never read as data).
    let status = error_status(dir);
    let err = run(
        dir,
        RawResponse {
            status,
            retry_after: None,
            body: file(dir, "error"),
        },
        T1,
    )
    .await
    .unwrap_err();
    assert!(
        err.contains(&format!("http status {status}")),
        "{dir}: error mapped to `{err}`"
    );
    let as_data = run(dir, RawResponse::ok(file(dir, "error")), T1).await;
    assert!(
        as_data.as_ref().is_err() || as_data.as_ref().is_ok_and(Vec::is_empty),
        "{dir}: error body read as data {as_data:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn fixture_families_bcb() {
    for dir in ["bcb/sgs", "bcb/ptax", "bcb/focus", "bcb/selic_auctions"] {
        check_family(dir).await;
    }
}

#[tokio::test(start_paused = true)]
async fn fixture_families_fred() {
    for dir in ["fred/series", "fred/alfred"] {
        check_family(dir).await;
    }
}

#[tokio::test(start_paused = true)]
async fn fixture_families_ibge() {
    for dir in ["ibge/sidra", "ibge/calendario"] {
        check_family(dir).await;
    }
}

#[tokio::test(start_paused = true)]
async fn fixture_families_brapi() {
    check_family("brapi").await;
}

#[tokio::test(start_paused = true)]
async fn fixture_families_b3_cotahist() {
    check_family("b3_cotahist").await;
}

/// The SGS revision also flips a forward-filled 432 row from preliminary to final
/// (§4.8.2, Amendment A2).
#[tokio::test(start_paused = true)]
async fn fixture_families_bcb_sgs_preliminary_flip() {
    let success = run("bcb/sgs", RawResponse::ok(file("bcb/sgs", "success")), T1)
        .await
        .unwrap();
    let revision = run("bcb/sgs", RawResponse::ok(file("bcb/sgs", "revision")), T2)
        .await
        .unwrap();
    let day = date(2026, 12, 9);
    let before = success.iter().find(|r| r.0 == day).unwrap();
    let after = revision.iter().find(|r| r.0 == day).unwrap();
    assert_eq!(before.1, after.1, "same forward-filled value");
    assert!(before.2 && !after.2, "preliminary at T1, final at T2");
}

// ------------------------------------------------------------------ inventories

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyRow {
    name: String,
    treatment: String,
    #[serde(default)]
    dirs: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Families {
    family: Vec<FamilyRow>,
    #[serde(default)]
    extended: Vec<FamilyRow>,
}

const TREATMENTS: [&str; 7] = [
    "ported",
    "extended",
    "global_api",
    "spec_0007",
    "not_ported_provenance",
    "excluded_tos",
    "deferred",
];

fn families() -> Families {
    let text = std::fs::read_to_string(fixtures_root().join("FAMILIES.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

#[test]
fn families_toml_lists_24_families_with_one_treatment_each() {
    let f = families();
    assert_eq!(f.family.len(), 24, "PersonalBB has 24 fixture families");
    let names: BTreeSet<&str> = f
        .family
        .iter()
        .chain(&f.extended)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names.len(), 27, "family names are unique");
    for row in f.family.iter().chain(&f.extended) {
        assert!(
            TREATMENTS.contains(&row.treatment.as_str()),
            "{}: treatment `{}` not in the closed set",
            row.name,
            row.treatment
        );
    }
    assert!(f.family.iter().all(|r| r.treatment != "extended"));
    assert!(f.extended.iter().all(|r| r.treatment == "extended"));
    let count = |t: &str| f.family.iter().filter(|r| r.treatment == t).count();
    assert_eq!(
        [
            count("ported"),
            count("global_api"),
            count("spec_0007"),
            count("not_ported_provenance"),
            count("excluded_tos"),
            count("deferred"),
        ],
        [2, 2, 4, 4, 6, 6]
    );
}

#[test]
fn fixture_discovery_matches_families_toml() {
    let f = families();
    let declared: BTreeSet<String> = f
        .family
        .iter()
        .chain(&f.extended)
        .flat_map(|r| r.dirs.iter().cloned())
        .collect();
    assert_eq!(discover_families(&fixtures_root()), declared);
    // Every ported / extended directory holds the four-file shape of §4.8.2.
    let shaped: BTreeSet<String> = f
        .family
        .iter()
        .chain(&f.extended)
        .filter(|r| matches!(r.treatment.as_str(), "ported" | "extended"))
        .flat_map(|r| r.dirs.iter().cloned())
        .collect();
    assert_eq!(shaped, FAMILY_DIRS.iter().map(|d| (*d).to_owned()).collect());
    for dir in &shaped {
        for case in ["success", "empty", "revision", "error"] {
            let path = fixtures_root().join(format!("{dir}/{case}.{}", ext(dir)));
            assert!(path.is_file(), "{} missing", path.display());
        }
    }
}

#[test]
fn fixtures_provenance() {
    let rows = inventory();
    let problems = inventory_violations(&fixtures_root(), &rows);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let problems = origin_violations(&rows);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // brapi and COTAHIST fixtures are synthetic.
    for row in &rows {
        if matches!(row.provider.as_str(), "brapi" | "b3_cotahist") {
            assert_eq!(row.origin, "synthetic", "{}", row.path);
        }
    }
}

#[test]
fn fixtures_provenance_rejects_a_paid_vendor_capture() {
    let rows = vec![FixtureRow {
        path: "brapi/success.json".into(),
        provider: "brapi".into(),
        origin: "official_public".into(),
        status: 200,
    }];
    let problems = origin_violations(&rows);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("must be synthetic"));
}

const TEMP_TREE: [&str; 4] = [
    "news/x.xml",
    "brapi/success.json",
    "rates/a/success.csv",
    "econ_calendar/b/c.ics",
];

#[test]
fn fixture_discovery_skips_carved_out_folders() {
    let tree = TempTree::new("discovery", &TEMP_TREE);
    let found = discover_families(&tree.0);
    assert_eq!(found, BTreeSet::from(["brapi".to_owned()]));
}

#[test]
fn fixtures_provenance_requires_rows_for_rates_and_econ_calendar() {
    let tree = TempTree::new("provenance", &TEMP_TREE);
    let row = |path: &str, provider: &str| FixtureRow {
        path: path.into(),
        provider: provider.into(),
        origin: "synthetic".into(),
        status: 200,
    };
    let brapi = row("brapi/success.json", "brapi");
    let rates = row("rates/a/success.csv", "bcb");
    let ecal = row("econ_calendar/b/c.ics", "ibge");

    // No row for the rates file: fails and names it.
    let p = inventory_violations(&tree.0, &[brapi.clone(), ecal.clone()]);
    assert_eq!(p, ["rates/a/success.csv: no FIXTURES.toml row"]);
    // No row for the econ_calendar file: fails and names it.
    let p = inventory_violations(&tree.0, &[brapi.clone(), rates.clone()]);
    assert_eq!(p, ["econ_calendar/b/c.ics: no FIXTURES.toml row"]);
    // A duplicated row fails too.
    let p = inventory_violations(&tree.0, &[brapi.clone(), rates.clone(), rates.clone(), ecal.clone()]);
    assert_eq!(p, ["rates/a/success.csv: 2 FIXTURES.toml rows"]);
    // Exactly one row per non-news file passes, with no row for news/x.xml.
    let p = inventory_violations(&tree.0, &[brapi, rates, ecal]);
    assert!(p.is_empty(), "{p:?}");
}
