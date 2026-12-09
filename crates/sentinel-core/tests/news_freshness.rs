//! SPEC-0032 §4.2.3: `classify_source_health` and `frame_badge` at every boundary
//! (§7 N1 "Core model").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use sentinel_core::news::{classify_source_health, frame_badge, NewsSourceHealth};
use sentinel_core::FreshnessBadge;

const T0: i64 = 1_796_000_000_000_000_000;
const SEC: i64 = 1_000_000_000;
const MIN: i64 = 60 * SEC;

use NewsSourceHealth::{Blocked, Degraded, Failing, Ok as Healthy};

#[test]
fn degraded_boundary_is_two_intervals_plus_60s() {
    for interval_s in [0u64, 60, 300, 900, 3_600] {
        let interval = Duration::from_secs(interval_s);
        let limit = 2 * i64::try_from(interval_s).unwrap() * SEC + 60 * SEC;
        let last = T0;
        let at = |delta: i64| classify_source_health(false, Some(last), 0, interval, last + delta);
        assert_eq!(
            at(limit - 1),
            Healthy,
            "interval {interval_s}s: limit - 1 ns"
        );
        assert_eq!(
            at(limit),
            Healthy,
            "interval {interval_s}s: exactly the limit"
        );
        assert_eq!(
            at(limit + 1),
            Degraded,
            "interval {interval_s}s: limit + 1 ns"
        );
        assert_eq!(at(0), Healthy);
    }
}

#[test]
fn failures_two_versus_three() {
    let interval = Duration::from_secs(300);
    let now = T0 + 10 * SEC;
    assert_eq!(
        classify_source_health(false, Some(T0), 0, interval, now),
        Healthy
    );
    assert_eq!(
        classify_source_health(false, Some(T0), 2, interval, now),
        Healthy
    );
    assert_eq!(
        classify_source_health(false, Some(T0), 3, interval, now),
        Failing
    );
    assert_eq!(
        classify_source_health(false, Some(T0), u32::MAX, interval, now),
        Failing
    );
    // Two failures with a stale success: Degraded; three: Failing wins.
    let stale = T0 + 3_600 * SEC;
    assert_eq!(
        classify_source_health(false, Some(T0), 2, interval, stale),
        Degraded
    );
    assert_eq!(
        classify_source_health(false, Some(T0), 3, interval, stale),
        Failing
    );
}

#[test]
fn blocked_overrides_everything() {
    let interval = Duration::from_secs(300);
    assert_eq!(
        classify_source_health(true, Some(T0), 0, interval, T0),
        Blocked
    );
    assert_eq!(
        classify_source_health(true, Some(T0), 5, interval, T0),
        Blocked
    );
    assert_eq!(classify_source_health(true, None, 0, interval, T0), Blocked);
    assert_eq!(
        classify_source_health(true, None, 9, interval, T0 + 86_400 * SEC),
        Blocked
    );
}

#[test]
fn never_succeeded_is_degraded_unless_failing() {
    let interval = Duration::from_secs(300);
    assert_eq!(
        classify_source_health(false, None, 0, interval, T0),
        Degraded
    );
    assert_eq!(
        classify_source_health(false, None, 2, interval, T0),
        Degraded
    );
    assert_eq!(
        classify_source_health(false, None, 3, interval, T0),
        Failing
    );
}

#[test]
fn success_in_the_future_is_ok_and_extremes_do_not_panic() {
    let interval = Duration::from_secs(300);
    assert_eq!(
        classify_source_health(false, Some(T0 + MIN), 0, interval, T0),
        Healthy
    );
    assert_eq!(
        classify_source_health(false, Some(i64::MAX), 0, interval, i64::MIN),
        Healthy
    );
    assert_eq!(
        classify_source_health(false, Some(i64::MIN), 0, interval, i64::MAX),
        Degraded
    );
    assert_eq!(
        classify_source_health(false, Some(T0), 0, Duration::MAX, i64::MAX),
        Healthy
    );
}

#[test]
fn frame_badge_polled_thresholds() {
    let at = |age: i64| frame_badge(T0, T0 + age);
    assert_eq!(at(0), FreshnessBadge::Live);
    assert_eq!(at(MIN - 1), FreshnessBadge::Live);
    assert_eq!(at(MIN), FreshnessBadge::DelayedShort);
    assert_eq!(at(MIN + 1), FreshnessBadge::DelayedShort);
    assert_eq!(at(20 * MIN - 1), FreshnessBadge::DelayedShort);
    assert_eq!(at(20 * MIN), FreshnessBadge::DelayedShort);
    assert_eq!(at(20 * MIN + 1), FreshnessBadge::Stale);
    assert_eq!(at(86_400 * SEC), FreshnessBadge::Stale);
}

#[test]
fn frame_badge_future_polled_at_is_live() {
    assert_eq!(frame_badge(T0 + SEC, T0), FreshnessBadge::Live);
    assert_eq!(frame_badge(T0 + 30 * MIN, T0), FreshnessBadge::Live);
    assert_eq!(frame_badge(i64::MAX, i64::MIN), FreshnessBadge::Live);
    assert_eq!(frame_badge(i64::MIN, i64::MAX), FreshnessBadge::Stale);
}
