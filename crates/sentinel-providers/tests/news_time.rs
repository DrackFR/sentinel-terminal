#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.6.1 (published time, basis, 15-minute future guard, D3 date-only rule)
//! and §4.6.2 (maximum item age), through `resolve_published` and RSS fixtures.

use std::path::PathBuf;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::news::PublishedBasis;
use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::rss::{parse_rss, rss_candidates};
use sentinel_providers::news::sources::fed_press::{FedPress, DESCRIPTOR as FED};
use sentinel_providers::news::time::{
    date_only_instant, resolve_published, ResolvedTime, TimeFormat, FUTURE_SKEW_NS,
};
use sentinel_providers::news::ItemReject;

const MIN_NS: i64 = 60 * 1_000_000_000;

fn ns(rfc3339: &str) -> i64 {
    let t: Timestamp = rfc3339.parse().unwrap();
    i64::try_from(t.as_nanosecond()).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/news")
        .join("shared")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn source(published_ns: i64) -> ResolvedTime {
    ResolvedTime {
        published_ns,
        basis: PublishedBasis::Source,
    }
}

fn capture(received_ns: i64) -> ResolvedTime {
    ResolvedTime {
        published_ns: received_ns,
        basis: PublishedBasis::Capture,
    }
}

fn resolve(raw: &str, format: TimeFormat, received_ns: i64) -> ResolvedTime {
    resolve_published(Some(raw), format, None, received_ns)
}

#[test]
fn explicit_offsets_give_source() {
    let received = ns("2026-12-08T13:00:00Z");
    let expected = source(ns("2026-12-07T15:00:00Z"));
    let cases: &[(&str, TimeFormat)] = &[
        ("Mon, 07 Dec 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 UT", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 Z", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 +0000", TimeFormat::Rfc2822),
        ("07 Dec 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 10:00:00 -0500", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 16:00:00 +0100", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00 GMT", TimeFormat::Rfc2822),
        ("2026-12-07T12:00:00-03:00", TimeFormat::Rfc3339),
        ("2026-12-07T16:00:00+01:00", TimeFormat::Rfc3339),
        ("2026-12-07T15:00:00Z", TimeFormat::Rfc3339),
        ("2026-12-07T15:00:00.000Z", TimeFormat::Rfc3339),
        ("2026-12-07T12:00:00-03:00", TimeFormat::DcDate),
        ("2026-12-07T16:00:00+01:00", TimeFormat::DcDate),
        ("Mon, 07 Dec 2026 10:00:00 -0500", TimeFormat::DcDate),
    ];
    for (raw, format) in cases {
        assert_eq!(
            resolve(raw, *format, received),
            expected,
            "{raw} {format:?}"
        );
    }
    // Surrounding whitespace (CDATA padding) is trimmed.
    assert_eq!(
        resolve(
            "  \n Mon, 07 Dec 2026 15:00:00 GMT   \n    ",
            TimeFormat::Rfc2822,
            received
        ),
        expected
    );
    // An offset stamp that lands 90 minutes after the receive time is Capture.
    assert_eq!(
        resolve(
            "Tue, 08 Dec 2026 09:30:00 -0500",
            TimeFormat::Rfc2822,
            received
        ),
        capture(received)
    );
}

#[test]
fn rfc3339_and_rfc2822_independent_instants() {
    let received = ns("2026-12-31T00:00:00Z");
    assert_eq!(
        resolve(
            "Mon, 07 Dec 2026 10:00:00 -0500",
            TimeFormat::Rfc2822,
            received
        ),
        source(ns("2026-12-07T15:00:00Z"))
    );
    assert_eq!(
        resolve("2026-12-07T12:00:00-03:00", TimeFormat::Rfc3339, received),
        source(ns("2026-12-07T15:00:00Z"))
    );
    assert_eq!(
        resolve("2026-12-07T16:00:00+01:00", TimeFormat::Rfc3339, received),
        source(ns("2026-12-07T15:00:00Z"))
    );
    assert_eq!(
        resolve(
            "Thu, 10 Dec 2026 23:59:59 GMT",
            TimeFormat::Rfc2822,
            received
        ),
        source(ns("2026-12-10T23:59:59Z"))
    );
}

#[test]
fn zone_less_unparseable_and_alphabetic_zones_give_capture() {
    let received = ns("2026-12-08T13:00:00Z");
    let cases: &[(&str, TimeFormat)] = &[
        // Zone-less wall clocks (source_tz = None).
        ("Mon, 07 Dec 2026 15:00:00", TimeFormat::Rfc2822),
        ("07 Dec 2026 15:00", TimeFormat::Rfc2822),
        ("2026-12-07T15:00:00", TimeFormat::Rfc3339),
        ("2026-12-07 15:00:00", TimeFormat::Rfc3339),
        ("2026-12-07T15:00:00", TimeFormat::DcDate),
        // Obsolete alphabetic and military zones.
        ("Mon, 07 Dec 2026 10:00:00 EST", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 07:00:00 PST", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 CET", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 A", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 BRT", TimeFormat::Rfc2822),
        // Weekday mismatch (07 Dec 2026 is a Monday).
        ("Tue, 07 Dec 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        ("Sun, 07 Dec 2026 15:00:00 +0000", TimeFormat::Rfc2822),
        ("Monday, 07 Dec 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        // Unparseable.
        ("not a date", TimeFormat::Rfc2822),
        ("SYNTHETIC", TimeFormat::Rfc3339),
        ("32 Dec 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        ("07 Foo 2026 15:00:00 GMT", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 25:00:00 GMT", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026 15:00:00 +05", TimeFormat::Rfc2822),
        ("2026-13-07T15:00:00Z", TimeFormat::Rfc3339),
        ("2026/12/07", TimeFormat::Rfc3339),
        ("1796734800", TimeFormat::DcDate),
        ("", TimeFormat::Rfc2822),
        ("   \n ", TimeFormat::Rfc2822),
    ];
    for (raw, format) in cases {
        assert_eq!(
            resolve(raw, *format, received),
            capture(received),
            "{raw:?} {format:?}"
        );
    }
    assert_eq!(
        resolve_published(None, TimeFormat::Rfc2822, None, received),
        capture(received)
    );
    // An overlong value is not parsed.
    let long = format!("Mon, 07 Dec 2026 15:00:00 GMT{}", " ".repeat(200) + "x");
    assert_eq!(
        resolve(&long, TimeFormat::Rfc2822, received),
        capture(received)
    );
}

#[test]
fn ibge_day_month_year_is_capture_without_source_tz() {
    let received = ns("2026-12-08T13:00:00Z");
    assert_eq!(
        resolve("07/12/2026 10:30:00", TimeFormat::DayMonthYear, received),
        capture(received)
    );
    // With a source zone (an amendment such as PF-8), it is a Source wall clock.
    assert_eq!(
        resolve_published(
            Some("07/12/2026 10:30:00"),
            TimeFormat::DayMonthYear,
            Some("America/Sao_Paulo"),
            received
        ),
        source(ns("2026-12-07T13:30:00Z"))
    );
    // Garbage stays Capture with or without a zone.
    for raw in [
        "07-12-2026 10:30:00",
        "31/02/2026 10:30:00",
        "07/12/2026",
        "SYNTHETIC",
    ] {
        assert_eq!(
            resolve_published(
                Some(raw),
                TimeFormat::DayMonthYear,
                Some("America/Sao_Paulo"),
                received
            ),
            capture(received),
            "{raw}"
        );
    }
}

#[test]
fn zone_less_wall_clock_with_source_tz() {
    let received = ns("2026-12-08T13:00:00Z");
    assert_eq!(
        resolve_published(
            Some("Mon, 07 Dec 2026 10:00:00"),
            TimeFormat::Rfc2822,
            Some("America/New_York"),
            received
        ),
        source(ns("2026-12-07T15:00:00Z"))
    );
    assert_eq!(
        resolve_published(
            Some("2026-12-07T16:00:00"),
            TimeFormat::Rfc3339,
            Some("Europe/Berlin"),
            received
        ),
        source(ns("2026-12-07T15:00:00Z"))
    );
    // DST fall-back ambiguity resolves `.later()`: 01:30 on 2026-11-01 in New York is
    // first EDT (05:30Z), then EST (06:30Z).
    assert_eq!(
        resolve_published(
            Some("2026-11-01T01:30:00"),
            TimeFormat::Rfc3339,
            Some("America/New_York"),
            received
        ),
        source(ns("2026-11-01T06:30:00Z"))
    );
}

#[test]
fn future_guard_is_15_minutes_inclusive() {
    assert_eq!(FUTURE_SKEW_NS, 15 * MIN_NS);
    let received = ns("2026-12-08T13:00:00Z");
    assert_eq!(
        resolve(
            "Tue, 08 Dec 2026 13:15:00 GMT",
            TimeFormat::Rfc2822,
            received
        ),
        source(ns("2026-12-08T13:15:00Z"))
    );
    assert_eq!(
        resolve(
            "Tue, 08 Dec 2026 13:16:00 GMT",
            TimeFormat::Rfc2822,
            received
        ),
        capture(received)
    );
    assert_eq!(
        resolve(
            "Tue, 08 Dec 2026 13:15:01 GMT",
            TimeFormat::Rfc2822,
            received
        ),
        capture(received)
    );
    assert_eq!(
        resolve("2026-12-08T13:15:00Z", TimeFormat::Rfc3339, received),
        source(ns("2026-12-08T13:15:00Z"))
    );
    assert_eq!(
        resolve(
            "2026-12-08T13:15:00.000000001Z",
            TimeFormat::Rfc3339,
            received
        ),
        capture(received)
    );
    assert_eq!(
        resolve("2026-12-08T13:16:00Z", TimeFormat::Rfc3339, received),
        capture(received)
    );
}

#[test]
fn date_only_d3_examples() {
    let rfc = "Mon, 07 Dec 2026";
    // Received D+1 13:00Z: the D3 instant D+1 12:00Z is in the past → Source.
    let received = ns("2026-12-08T13:00:00Z");
    assert_eq!(
        resolve(rfc, TimeFormat::Rfc2822, received),
        source(ns("2026-12-08T12:00:00Z"))
    );
    // Received on D at 15:00Z: D+1 12:00Z is 21 h ahead → Capture.
    let received_early = ns("2026-12-07T15:00:00Z");
    assert_eq!(
        resolve(rfc, TimeFormat::Rfc2822, received_early),
        capture(received_early)
    );
    // Same date in the other date-only forms.
    for (raw, format) in [
        ("07 Dec 2026", TimeFormat::Rfc2822),
        ("Mon, 07 Dec 2026", TimeFormat::DcDate),
        ("2026-12-07", TimeFormat::DcDate),
        ("2026-12-07", TimeFormat::Rfc3339),
        (" 2026-12-07 \n", TimeFormat::Rfc3339),
    ] {
        assert_eq!(
            resolve(raw, format, received),
            source(ns("2026-12-08T12:00:00Z")),
            "{raw:?} {format:?}"
        );
        assert_eq!(
            resolve(raw, format, received_early),
            capture(received_early),
            "{raw:?}"
        );
    }
    // The guard applies to t: exactly t − 15 min is Source, one ns earlier is Capture.
    let t = ns("2026-12-08T12:00:00Z");
    assert_eq!(
        resolve(rfc, TimeFormat::Rfc2822, t - FUTURE_SKEW_NS),
        source(t)
    );
    assert_eq!(
        resolve(rfc, TimeFormat::Rfc2822, t - FUTURE_SKEW_NS - 1),
        capture(t - FUTURE_SKEW_NS - 1)
    );
    // Weekday mismatch on a date-only value is Capture.
    assert_eq!(
        resolve("Tue, 07 Dec 2026", TimeFormat::Rfc2822, received),
        capture(received)
    );
    // An invalid calendar date is Capture.
    assert_eq!(
        resolve("2026-02-30", TimeFormat::Rfc3339, received),
        capture(received)
    );
}

#[test]
fn date_only_instant_with_and_without_zone() {
    let d = Date::new(2026, 12, 7).unwrap();
    assert_eq!(date_only_instant(d, None), Some(ns("2026-12-08T12:00:00Z")));
    assert_eq!(
        date_only_instant(d, Some("America/Sao_Paulo")),
        Some(ns("2026-12-08T03:00:00Z"))
    );
    assert_eq!(
        date_only_instant(d, Some("Europe/Frankfurt")),
        None,
        "unknown IANA zone"
    );
    assert_eq!(
        date_only_instant(d, Some("Europe/Berlin")),
        Some(ns("2026-12-07T23:00:00Z"))
    );
    // Year end.
    assert_eq!(
        date_only_instant(Date::new(2026, 12, 31).unwrap(), None),
        Some(ns("2027-01-01T12:00:00Z"))
    );
    // Through resolve_published with a source zone.
    assert_eq!(
        resolve_published(
            Some("2026-12-07"),
            TimeFormat::Rfc3339,
            Some("America/Sao_Paulo"),
            ns("2026-12-08T13:00:00Z")
        ),
        source(ns("2026-12-08T03:00:00Z"))
    );
    // An unknown zone gives Capture rather than a guess.
    let received = ns("2026-12-08T13:00:00Z");
    assert_eq!(
        resolve_published(
            Some("2026-12-07"),
            TimeFormat::Rfc3339,
            Some("Not/AZone"),
            received
        ),
        capture(received)
    );
}

/// No date-only input ever yields midnight UTC of D, for many dates, forms and receive
/// times; every outcome is either the D3 instant (Source) or the receive time (Capture).
#[test]
fn date_only_never_midnight_utc_of_d() {
    const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut checked = 0u32;
    let mut sources = 0u32;
    let mut captures = 0u32;
    let start = Date::new(2026, 11, 20).unwrap();
    for offset in 0..40i64 {
        let d = start.checked_add(jiff::Span::new().days(offset)).unwrap();
        let midnight = ns(&format!("{d}T00:00:00Z"));
        let d3 = ns(&format!("{}T12:00:00Z", d.tomorrow().unwrap()));
        let wd = WEEKDAYS[usize::from(d.weekday().to_monday_zero_offset().unsigned_abs())];
        let mon = MONTHS[usize::try_from(d.month() - 1).unwrap()];
        let rfc_wd = format!("{wd}, {:02} {mon} {}", d.day(), d.year());
        let rfc = format!("{} {mon} {}", d.day(), d.year());
        let iso = d.to_string();
        let inputs = [
            (rfc_wd.clone(), TimeFormat::Rfc2822),
            (rfc, TimeFormat::Rfc2822),
            (rfc_wd, TimeFormat::DcDate),
            (iso.clone(), TimeFormat::DcDate),
            (iso, TimeFormat::Rfc3339),
        ];
        // Receive times from D−1 00:00Z to D+3 00:00Z in 37-minute steps, plus edges.
        let mut receives: Vec<i64> = (0..)
            .map(|k: i64| midnight - 24 * 60 * MIN_NS + k * 37 * MIN_NS)
            .take_while(|&r| r <= midnight + 3 * 24 * 60 * MIN_NS)
            .collect();
        receives.extend([
            midnight - 1,
            midnight + 1,
            d3 - FUTURE_SKEW_NS,
            d3 - FUTURE_SKEW_NS - 1,
            d3,
        ]);
        for (raw, format) in &inputs {
            for &received in &receives {
                let got = resolve(raw, *format, received);
                assert_ne!(
                    got.published_ns, midnight,
                    "{raw} {format:?} received {received}"
                );
                match got.basis {
                    PublishedBasis::Source => {
                        assert_eq!(got.published_ns, d3, "{raw}");
                        assert!(received >= d3 - FUTURE_SKEW_NS, "{raw}");
                        sources += 1;
                    }
                    PublishedBasis::Capture => {
                        assert_eq!(got.published_ns, received, "{raw}");
                        assert!(received < d3 - FUTURE_SKEW_NS, "{raw}");
                        captures += 1;
                    }
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 10_000);
    assert!(sources > 1_000 && captures > 1_000);
}

/// RSS fixture: `pubDate` wrapped in CDATA with trailing whitespace parses as Source.
#[test]
fn fixture_cdata_pubdate_with_trailing_whitespace() {
    let body = fixture("time_cdata_pubdate.xml");
    let received = ns("2026-12-08T13:00:00Z");
    let ctx = ParseContext::new(received);
    let feed = parse_rss(&body, true, true, &ctx).unwrap();
    let (raw, format) = feed.entries[0].time.clone().unwrap();
    assert_eq!(format, TimeFormat::Rfc2822);
    assert_ne!(raw.trim(), raw, "fixture pubDate carries whitespace");
    let ctx = ParseContext::new(received);
    let items = rss_candidates(&FED, &body, None, &ctx).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].published_ns, ns("2026-12-07T15:00:00Z"));
    assert_eq!(items[0].published_basis, PublishedBasis::Source);
}

/// RSS fixtures through `fed_press`: future, zone-less, date-only and stale items.
#[test]
fn fixture_time_cases_through_fed_press() {
    let received = ns("2026-12-08T13:00:00Z");

    let ctx = ParseContext::new(received);
    let items = FedPress
        .parse(0, &fixture("time_future_pubdate.xml"), &ctx)
        .unwrap();
    assert_eq!(items.len(), 2);
    let by_headline = |h: &str| items.iter().find(|i| i.headline == h).unwrap();
    let ahead16 = by_headline("SYNTHETIC sixteen minutes ahead");
    assert_eq!(ahead16.published_basis, PublishedBasis::Capture);
    assert_eq!(ahead16.published_ns, received);
    let ahead15 = by_headline("SYNTHETIC fifteen minutes ahead");
    assert_eq!(ahead15.published_basis, PublishedBasis::Source);
    assert_eq!(ahead15.published_ns, ns("2026-12-08T13:15:00Z"));

    let ctx = ParseContext::new(received);
    let items = FedPress
        .parse(0, &fixture("time_zoneless_pubdate.xml"), &ctx)
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].published_basis, PublishedBasis::Capture);
    assert_eq!(items[0].published_ns, received);

    let ctx = ParseContext::new(received);
    let items = FedPress
        .parse(0, &fixture("time_date_only_pubdate.xml"), &ctx)
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].published_basis, PublishedBasis::Source);
    assert_eq!(items[0].published_ns, ns("2026-12-08T12:00:00Z"));
    let early = ns("2026-12-07T15:00:00Z");
    let ctx = ParseContext::new(early);
    let items = FedPress
        .parse(0, &fixture("time_date_only_pubdate.xml"), &ctx)
        .unwrap();
    assert_eq!(items[0].published_basis, PublishedBasis::Capture);
    assert_eq!(items[0].published_ns, early);

    // Stale: Source basis older than 30 days is rejected TooOld; the fresh one stays.
    let ctx = ParseContext::new(received);
    let items = FedPress
        .parse(0, &fixture("time_stale_item.xml"), &ctx)
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].headline, "SYNTHETIC fresh item");
    let counters = ctx.counters();
    assert_eq!(counters.items_seen, 2);
    assert_eq!(counters.rejected.get(&ItemReject::TooOld), Some(&1));
}

/// Max-age boundary (§4.6.2): exactly 30 days old is kept, one second more is TooOld.
#[test]
fn max_age_boundary_through_fed_press() {
    let doc = |stamp: &str| {
        format!(
            r#"<rss version="2.0"><channel><title>SYNTHETIC feed</title><item><title>SYNTHETIC age item</title><link>https://www.federalreserve.gov/newsevents/synthetic-age.htm</link><guid>synthetic-age</guid><pubDate>{stamp}</pubDate></item></channel></rss>"#
        )
    };
    let received = ns("2026-12-08T13:00:00Z");
    // 2026-11-08 is a Sunday.
    let ctx = ParseContext::new(received);
    let kept = FedPress
        .parse(0, doc("Sun, 08 Nov 2026 13:00:00 GMT").as_bytes(), &ctx)
        .unwrap();
    assert_eq!(kept.len(), 1);
    let ctx = ParseContext::new(received);
    let dropped = FedPress
        .parse(0, doc("Sun, 08 Nov 2026 12:59:59 GMT").as_bytes(), &ctx)
        .unwrap();
    assert!(dropped.is_empty());
    assert_eq!(ctx.counters().rejected.get(&ItemReject::TooOld), Some(&1));
    // Capture items are never TooOld.
    let ctx = ParseContext::new(received);
    let capture_item = FedPress
        .parse(0, doc("not a date").as_bytes(), &ctx)
        .unwrap();
    assert_eq!(capture_item.len(), 1);
}
