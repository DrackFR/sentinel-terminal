//! SPEC-0028 §4.6.5: ALFRED dates map to the next day in America/Chicago, and the
//! transform keeps only observations visible as of the query.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{fixture, gateway, ts, StubResolver};
use jiff::civil::date;
use sentinel_core::{DataHubTopic, DataProvider, ProviderOutput, ProviderRequest, SeriesId};
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::fred_alfred::{
    realtime_end_exclusive, realtime_start_known_at, FredAlfred,
};

#[tokio::test(start_paused = true)]
async fn fred_transform_respects_is_visible_as_of() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let p = FredAlfred::with_url(
        gateway(&t),
        SecretString::new("FRED-KEY-0123456789abcdef"),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap();
    let q = p
        .transform_query(&ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
            as_of_date: ts("2026-12-07T12:00:00Z"),
            start: None,
            end: None,
        })
        .unwrap();
    let mut raw = p.extract_raw(&q).await.unwrap();
    // One second before the revision became known (start of 2026-11-14, Chicago):
    // the first vintage is still current and the revision is not yet visible.
    let as_of = ts("2026-11-14T05:59:59Z");
    raw.query.as_of = as_of;
    let ProviderOutput::MacroObservations(visible) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!("macro observations expected")
    };
    assert!(visible.iter().all(|o| o.is_visible_as_of(as_of)));
    let values: Vec<f64> = visible.iter().map(|o| o.value).collect();
    assert!(values.contains(&320.0), "{values:?}");
    assert!(!values.contains(&320.5), "{values:?}");
}

#[test]
fn alfred_dates_map_to_next_day_chicago() {
    // Winter (CST, UTC-6) and summer (CDT, UTC-5).
    assert_eq!(
        realtime_start_known_at(date(2020, 2, 27)).unwrap(),
        ts("2020-02-28T06:00:00Z")
    );
    assert_eq!(
        realtime_start_known_at(date(2020, 4, 29)).unwrap(),
        ts("2020-04-30T05:00:00Z")
    );
    // realtime_end is inclusive in ALFRED: the vintage stops being current at the
    // start of the day after the next day.
    assert_eq!(
        realtime_end_exclusive(date(2020, 2, 26)).unwrap(),
        ts("2020-02-28T06:00:00Z")
    );
    // A DST switch day (2020-03-08 in Chicago) still maps to local midnight.
    assert_eq!(
        realtime_start_known_at(date(2020, 3, 7)).unwrap(),
        ts("2020-03-08T06:00:00Z")
    );
    assert_eq!(
        realtime_start_known_at(date(2020, 3, 8)).unwrap(),
        ts("2020-03-09T05:00:00Z")
    );
}
