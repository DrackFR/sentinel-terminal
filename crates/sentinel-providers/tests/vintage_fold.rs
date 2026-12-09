//! SPEC-0028 §4.6.1–§4.6.2 vintage-segment fold vectors (§7 M2).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_providers::vintage::{
    apply_deltas, fold_capture, open_segments, values_equal, Capture, KnownAtBasis, SegmentDelta,
    VintageSegment, RELEASE_GAP_DAYS, VALUE_REL_TOL,
};

fn d(s: &str) -> Date {
    s.parse().unwrap()
}

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn none(_: Date) -> Option<Timestamp> {
    None
}

fn fold(
    segments: &mut Vec<VintageSegment>,
    at: &str,
    rows: &[(Date, Option<f64>, bool)],
    official: &dyn Fn(Date) -> Option<Timestamp>,
) -> Vec<SegmentDelta> {
    let capture = Capture {
        series_id: "bcb.sgs.433",
        vintage_prefix: "bcb-sgs-433",
        captured_at: ts(at),
        rows,
        official_known_at: official,
    };
    let deltas = fold_capture(&open_segments(segments), &capture);
    apply_deltas(segments, &deltas);
    deltas
}

#[derive(Debug, Default, PartialEq)]
struct Counts {
    new: usize,
    extend: usize,
    close: usize,
    ignored: usize,
}

fn counts(deltas: &[SegmentDelta]) -> Counts {
    let mut c = Counts::default();
    for delta in deltas {
        match delta {
            SegmentDelta::New(_) => c.new += 1,
            SegmentDelta::Extend { .. } => c.extend += 1,
            SegmentDelta::Close { .. } => c.close += 1,
            SegmentDelta::Ignored { .. } => c.ignored += 1,
        }
    }
    c
}

const T1: &str = "2026-01-10T12:00:00Z";
const T2: &str = "2026-02-10T12:00:00Z";
const T3: &str = "2026-03-10T12:00:00Z";

#[test]
fn fold_normative_vector() {
    let mut segs = Vec::new();
    let c1 = fold(
        &mut segs,
        T1,
        &[
            (d("2025-10-01"), Some(1.0), false),
            (d("2025-11-01"), Some(2.0), false),
        ],
        &none,
    );
    assert_eq!(
        counts(&c1),
        Counts {
            new: 2,
            ..Counts::default()
        }
    );

    let c2 = fold(
        &mut segs,
        T2,
        &[
            (d("2025-10-01"), Some(1.0), false),
            (d("2025-11-01"), Some(2.5), false),
            (d("2025-12-01"), Some(3.0), false),
        ],
        &none,
    );
    assert_eq!(
        counts(&c2),
        Counts {
            new: 2,
            extend: 1,
            close: 1,
            ignored: 0
        }
    );
    // Sorted by date, Close before New.
    let dates: Vec<Date> = c2.iter().map(SegmentDelta::observation_date).collect();
    assert_eq!(
        dates,
        [
            d("2025-10-01"),
            d("2025-11-01"),
            d("2025-11-01"),
            d("2025-12-01")
        ]
    );
    assert!(matches!(c2[1], SegmentDelta::Close { .. }));
    assert!(matches!(c2[2], SegmentDelta::New(_)));

    let c3 = fold(
        &mut segs,
        T3,
        &[
            (d("2025-11-01"), Some(2.0), false),
            (d("2025-12-01"), Some(3.0), false),
            (d("2026-01-01"), None, false),
        ],
        &none,
    );
    assert_eq!(
        counts(&c3),
        Counts {
            new: 1,
            extend: 1,
            close: 1,
            ignored: 0
        }
    );
    let mut touched: Vec<Date> = c3.iter().map(SegmentDelta::observation_date).collect();
    touched.dedup();
    assert_eq!(touched.len(), 2, "2 dates touched");

    let c4 = fold(
        &mut segs,
        "2026-01-01T00:00:00Z",
        &[(d("2025-11-01"), Some(9.0), false)],
        &none,
    );
    assert_eq!(
        counts(&c4),
        Counts {
            ignored: 1,
            ..Counts::default()
        }
    );

    let nov: Vec<f64> = segs
        .iter()
        .filter(|s| s.observation_date == d("2025-11-01"))
        .map(|s| s.value)
        .collect();
    assert_eq!(nov, [2.0, 2.5, 2.0]);
    // A return to an earlier value is still a new segment.
    let nov_ids: Vec<&str> = segs
        .iter()
        .filter(|s| s.observation_date == d("2025-11-01"))
        .map(|s| s.vintage_id.as_str())
        .collect();
    assert_ne!(nov_ids[0], nov_ids[2]);

    let oct: Vec<&VintageSegment> = segs
        .iter()
        .filter(|s| s.observation_date == d("2025-10-01"))
        .collect();
    assert_eq!(oct.len(), 1, "one vintage_id");
    assert_eq!(oct[0].first_seen, ts(T1));
    assert_eq!(oct[0].last_seen, ts(T2));
    assert_eq!(oct[0].realtime_end, None);
    assert_eq!(oct[0].known_at_basis, KnownAtBasis::Fetch);
    // Closed segments end at the replacing segment's known_at.
    let closed = segs
        .iter()
        .find(|s| s.observation_date == d("2025-11-01") && s.value == 2.5)
        .unwrap();
    assert_eq!(closed.realtime_end, Some(ts(T3)));
}

#[test]
fn fold_identical_recapture_reuses_vintage_id() {
    let mut segs = Vec::new();
    let rows = [(d("2025-10-01"), Some(1.0), false)];
    fold(&mut segs, T1, &rows, &none);
    let id = segs[0].vintage_id.clone();
    let again = fold(&mut segs, T2, &rows, &none);
    assert_eq!(
        again,
        [SegmentDelta::Extend {
            observation_date: d("2025-10-01"),
            vintage_id: id.clone(),
            last_seen: ts(T2),
        }]
    );
    // Within tolerance is still the same value.
    let near = [(d("2025-10-01"), Some(1.0 + VALUE_REL_TOL / 2.0), false)];
    assert!(matches!(
        fold(&mut segs, T3, &near, &none)[..],
        [SegmentDelta::Extend { .. }]
    ));
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].vintage_id, id);
    assert!(values_equal(1e12, 1e12 + 100.0));
    assert!(!values_equal(1.0, 1.0 + 1e-6));
}

#[test]
fn fold_official_basis_rules() {
    let date = d("2026-01-01");
    let release = ts("2026-02-01T12:00:00Z");
    let official = move |day: Date| (day == date).then_some(release);
    let rows = [(date, Some(5.0), false)];

    // Inside the 35-day window: Official, known_at = the release.
    let mut segs = Vec::new();
    let at_35 = "2026-03-08T12:00:00Z"; // release + 35 days
    fold(&mut segs, at_35, &rows, &official);
    assert_eq!(RELEASE_GAP_DAYS, 35);
    assert_eq!(segs[0].known_at_basis, KnownAtBasis::Official);
    assert_eq!(segs[0].known_at, release);
    assert_eq!(segs[0].first_seen, ts(at_35));

    // At 36 days: Fetch.
    let mut segs = Vec::new();
    fold(&mut segs, "2026-03-09T12:00:00Z", &rows, &official);
    assert_eq!(segs[0].known_at_basis, KnownAtBasis::Fetch);
    assert_eq!(segs[0].known_at, ts("2026-03-09T12:00:00Z"));

    // An earlier segment for the date: the revision is Fetch.
    let mut segs = Vec::new();
    fold(&mut segs, "2026-02-02T12:00:00Z", &rows, &official);
    assert_eq!(segs[0].known_at_basis, KnownAtBasis::Official);
    let revised = [(date, Some(5.5), false)];
    let deltas = fold(&mut segs, "2026-02-03T12:00:00Z", &revised, &official);
    let SegmentDelta::New(new) = &deltas[1] else {
        panic!("{deltas:?}")
    };
    assert_eq!(new.known_at_basis, KnownAtBasis::Fetch);
    assert_eq!(new.known_at, ts("2026-02-03T12:00:00Z"));
    assert!(
        matches!(&deltas[0], SegmentDelta::Close { realtime_end, .. } if *realtime_end == new.known_at)
    );

    // A release after the capture: Fetch.
    let mut segs = Vec::new();
    fold(&mut segs, "2026-02-01T11:59:59Z", &rows, &official);
    assert_eq!(segs[0].known_at_basis, KnownAtBasis::Fetch);
}

#[test]
fn fold_preliminary_flip_closes_even_with_the_same_value() {
    let date = d("2027-03-16");
    let mut segs = Vec::new();
    fold(
        &mut segs,
        "2027-03-15T12:00:00Z",
        &[(date, Some(11.0), true)],
        &none,
    );
    let deltas = fold(
        &mut segs,
        "2027-03-16T12:00:00Z",
        &[(date, Some(11.0), false)],
        &none,
    );
    assert_eq!(
        counts(&deltas),
        Counts {
            new: 1,
            close: 1,
            ..Counts::default()
        }
    );
}
