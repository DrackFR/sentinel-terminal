//! SPEC-0028 Amendment A2: forward-filled SGS 432 / 4389 rows are preliminary.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{DataHubTopic, DataProvider, MacroObservation, ProviderRequest, SeriesId};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::official::bcb::{Bcb, BcbConfig, BcbPayload};
use sentinel_providers::vintage::{
    apply_deltas, fold_capture, open_segments, Capture, KnownAtBasis, SegmentDelta, VintageSegment,
};

fn d(s: &str) -> Date {
    s.parse().unwrap()
}

/// Parses an SGS body of `(YYYY-MM-DD, valor)` rows captured at `at`.
fn parse(code: u32, at: &str, rows: &[(&str, &str)], drop: bool) -> Vec<MacroObservation> {
    let t = ScriptedTransport::new();
    let p = Bcb::with_endpoints(
        gateway(&t),
        BcbConfig {
            drop_preliminary: drop,
        },
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap();
    let series = format!("bcb.sgs.{code}");
    let query = p
        .transform_query(&ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
            as_of_date: ts(at),
            start: Some(date(2018, 1, 1)),
            end: Some(date(2027, 12, 31)),
        })
        .unwrap();
    let body: Vec<String> = rows
        .iter()
        .map(|(day, v)| {
            let day = d(day);
            format!(
                r#"{{"data":"{:02}/{:02}/{}","valor":"{v}"}}"#,
                day.day(),
                day.month(),
                day.year()
            )
        })
        .collect();
    p.parse_payload(&BcbPayload {
        bodies: vec![format!("[{}]", body.join(",")).into_bytes()],
        query,
        captured_at: ts(at),
    })
    .unwrap()
}

fn flags(obs: &[MacroObservation]) -> Vec<(String, bool)> {
    obs.iter()
        .map(|o| (o.observation_date.to_string(), o.is_preliminary))
        .collect()
}

fn no_official(_: Date) -> Option<Timestamp> {
    None
}

/// Parses and folds one capture into `segments`, returning its deltas.
fn capture(
    segments: &mut Vec<VintageSegment>,
    code: u32,
    at: &str,
    rows: &[(&str, &str)],
) -> Vec<SegmentDelta> {
    let obs = parse(code, at, rows, false);
    let rows: Vec<(Date, Option<f64>, bool)> = obs
        .iter()
        .map(|o| (o.observation_date, Some(o.value), o.is_preliminary))
        .collect();
    let series_id = format!("bcb.sgs.{code}");
    let prefix = format!("bcb-sgs-{code}");
    let cap = Capture {
        series_id: &series_id,
        vintage_prefix: &prefix,
        captured_at: ts(at),
        rows: &rows,
        official_known_at: &no_official,
    };
    let deltas = fold_capture(&open_segments(segments), &cap);
    apply_deltas(segments, &deltas);
    deltas
}

/// Short delta labels in emission order.
fn kinds(deltas: &[SegmentDelta]) -> Vec<String> {
    deltas
        .iter()
        .map(|delta| {
            let kind = match delta {
                SegmentDelta::New(_) => "New",
                SegmentDelta::Extend { .. } => "Extend",
                SegmentDelta::Close { .. } => "Close",
                SegmentDelta::Ignored { .. } => "Ignored",
            };
            format!("{kind} {}", delta.observation_date())
        })
        .collect()
}

/// The PIT-latest segment of `day` at `as_of`.
fn pit<'a>(segments: &'a [VintageSegment], day: &str, as_of: &str) -> &'a VintageSegment {
    let (day, as_of) = (d(day), ts(as_of));
    segments
        .iter()
        .filter(|s| {
            s.observation_date == day
                && s.known_at <= as_of
                && s.realtime_end.is_none_or(|end| end > as_of)
        })
        .max_by_key(|s| s.known_at)
        .unwrap()
}

#[test]
fn forward_filled_rows_flip_at_sao_paulo_midnight() {
    for code in [432, 4389] {
        let rows = [("2027-03-15", "11.00"), ("2027-03-16", "11.00")];
        assert_eq!(
            flags(&parse(code, "2027-03-16T02:59:59Z", &rows, false)),
            [("2027-03-15".into(), false), ("2027-03-16".into(), true)],
            "{code}"
        );
        assert_eq!(
            flags(&parse(code, "2027-03-16T03:00:00Z", &rows, false)),
            [("2027-03-15".into(), false), ("2027-03-16".into(), false)],
            "{code}"
        );
    }
}

#[test]
fn forward_filled_rows_use_brst_offsets() {
    for code in [432, 4389] {
        let rows = [("2018-02-11", "6.75")];
        assert_eq!(
            flags(&parse(code, "2018-02-11T01:59:59Z", &rows, false)),
            [("2018-02-11".into(), true)],
            "{code}"
        );
        assert_eq!(
            flags(&parse(code, "2018-02-11T02:00:00Z", &rows, false)),
            [("2018-02-11".into(), false)],
            "{code}"
        );
    }
}

#[test]
fn other_daily_series_are_never_forward_fill_preliminary() {
    let obs = parse(11, "2027-03-15T12:00:00Z", &[("2027-03-20", "0.05")], false);
    assert_eq!(flags(&obs), [("2027-03-20".into(), false)]);
}

#[test]
fn drop_preliminary_drops_forward_filled_rows() {
    for code in [432, 4389] {
        let rows = [
            ("2027-03-15", "11.00"),
            ("2027-03-16", "11.00"),
            ("2027-03-17", "11.00"),
        ];
        let obs = parse(code, "2027-03-15T12:00:00Z", &rows, true);
        assert_eq!(flags(&obs), [("2027-03-15".into(), false)], "{code}");
    }
    // A dropped row forms no segment; the first capture on or after its date starts a New
    // non-preliminary one.
    let mut segments = Vec::new();
    let obs = parse(
        432,
        "2027-03-15T12:00:00Z",
        &[("2027-03-16", "11.00")],
        true,
    );
    assert!(obs.is_empty());
    let deltas = capture(
        &mut segments,
        432,
        "2027-03-16T12:00:00Z",
        &[("2027-03-16", "11.00")],
    );
    assert_eq!(kinds(&deltas), ["New 2027-03-16"]);
    assert!(!segments[0].is_preliminary);
}

fn fold_sequence(code: u32) {
    let mut segments = Vec::new();
    let t1 = "2027-03-15T12:00:00Z";
    let t2 = "2027-03-16T12:00:00Z";
    let t3 = "2027-03-18T12:00:00Z";

    let deltas = capture(
        &mut segments,
        code,
        t1,
        &[
            ("2027-03-15", "11.00"),
            ("2027-03-16", "11.00"),
            ("2027-03-17", "11.00"),
        ],
    );
    assert_eq!(
        kinds(&deltas),
        ["New 2027-03-15", "New 2027-03-16", "New 2027-03-17"],
        "{code}"
    );
    let prelim: Vec<bool> = segments.iter().map(|s| s.is_preliminary).collect();
    assert_eq!(prelim, [false, true, true], "{code}");

    // T2: 03-16 flips preliminary -> final with the same value (a Copom hold).
    let deltas = capture(
        &mut segments,
        code,
        t2,
        &[
            ("2027-03-15", "11.00"),
            ("2027-03-16", "11.00"),
            ("2027-03-17", "11.00"),
        ],
    );
    assert_eq!(
        kinds(&deltas),
        [
            "Extend 2027-03-15",
            "Close 2027-03-16",
            "New 2027-03-16",
            "Extend 2027-03-17"
        ],
        "{code}"
    );
    let SegmentDelta::Close { realtime_end, .. } = &deltas[1] else {
        panic!("expected Close");
    };
    assert_eq!(*realtime_end, ts(t2));
    let SegmentDelta::New(seg) = &deltas[2] else {
        panic!("expected New");
    };
    assert!(!seg.is_preliminary);
    assert_eq!(seg.known_at, ts(t2));
    assert_eq!(seg.known_at_basis, KnownAtBasis::Fetch);
    assert!((seg.value - 11.0).abs() < 1e-12);
    let t1_vintage = segments
        .iter()
        .find(|s| s.observation_date == d("2027-03-16") && s.is_preliminary)
        .unwrap()
        .vintage_id
        .clone();
    assert_ne!(seg.vintage_id, t1_vintage, "a fresh capture_vintage");

    // PIT reads of 03-16 around T2.
    let at_t2 = pit(&segments, "2027-03-16", t2);
    assert!(!at_t2.is_preliminary);
    assert_eq!(at_t2.known_at, ts(t2));
    let before = pit(&segments, "2027-03-16", "2027-03-16T11:59:59Z");
    assert!(before.is_preliminary);
    assert_eq!(before.known_at, ts(t1));

    // A further capture of 03-16 identical to T2 extends.
    let deltas = capture(
        &mut segments,
        code,
        "2027-03-17T12:00:00Z",
        &[("2027-03-16", "11.00")],
    );
    assert_eq!(kinds(&deltas), ["Extend 2027-03-16"], "{code}");

    // T3: 03-17 becomes final with a new value; 03-18 is new.
    let deltas = capture(
        &mut segments,
        code,
        t3,
        &[("2027-03-17", "11.25"), ("2027-03-18", "11.25")],
    );
    assert_eq!(
        kinds(&deltas),
        ["Close 2027-03-17", "New 2027-03-17", "New 2027-03-18"],
        "{code}"
    );
    let SegmentDelta::New(seg) = &deltas[1] else {
        panic!("expected New");
    };
    assert_eq!(seg.known_at, ts(t3));
    assert!(!seg.is_preliminary);
}

#[test]
fn forward_fill_fold_sequence_432() {
    fold_sequence(432);
}

#[test]
fn forward_fill_fold_sequence_4389() {
    fold_sequence(4389);
}

#[test]
fn recapture_while_still_future_extends_the_preliminary_segment() {
    let mut segments = Vec::new();
    capture(
        &mut segments,
        432,
        "2027-03-15T12:00:00Z",
        &[("2027-03-17", "11.00")],
    );
    let deltas = capture(
        &mut segments,
        432,
        "2027-03-16T12:00:00Z",
        &[("2027-03-17", "11.00")],
    );
    assert_eq!(kinds(&deltas), ["Extend 2027-03-17"]);
    assert!(segments.iter().all(|s| s.is_preliminary));
}
