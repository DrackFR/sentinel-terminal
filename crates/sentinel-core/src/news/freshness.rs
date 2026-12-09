//! Source health and frame freshness badge (SPEC-0032 §4.2.3).
//!
//! The badge of a `news:stream` topic reflects when the source was last read
//! successfully, not the age of the newest headline: every successful poll emits a
//! frame, possibly empty. [`FreshnessPolicy`] and [`FreshnessBadge`] are reused unchanged.

use std::time::Duration;

use crate::freshness::{FreshnessBadge, FreshnessPolicy};

/// Health of one news source, for the host heartbeat (X-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NewsSourceHealth {
    /// Polled successfully within `2 × interval + 60 s`.
    Ok,
    /// Never succeeded, or the last success is older than `2 × interval + 60 s`.
    Degraded,
    /// Three or more consecutive failures.
    Failing,
    /// The source is blocked (`OptInBlocked` or descriptor-only).
    Blocked,
}

/// Grace added to `2 × interval` before a source counts as degraded.
pub const HEALTH_GRACE: Duration = Duration::from_secs(60);
/// Consecutive failures at which a source is failing.
pub const FAILING_AFTER: u32 = 3;

/// `Blocked` if `blocked`; `Failing` if `consecutive_failures >= 3`; `Degraded` if
/// `last_success_ns` is `None` or `now - last_success > 2 * interval + 60 s`; `Ok` otherwise.
#[must_use]
pub fn classify_source_health(
    blocked: bool,
    last_success_ns: Option<i64>,
    consecutive_failures: u32,
    interval: Duration,
    now_ns: i64,
) -> NewsSourceHealth {
    if blocked {
        return NewsSourceHealth::Blocked;
    }
    if consecutive_failures >= FAILING_AFTER {
        return NewsSourceHealth::Failing;
    }
    let Some(last) = last_success_ns else {
        return NewsSourceHealth::Degraded;
    };
    let limit = 2 * interval.as_nanos() + HEALTH_GRACE.as_nanos();
    let age = i128::from(now_ns) - i128::from(last);
    // A success "in the future" (clock skew) has age < 0 and is Ok.
    if age > 0 && age.unsigned_abs() > limit {
        NewsSourceHealth::Degraded
    } else {
        NewsSourceHealth::Ok
    }
}

/// Badge of a news frame at publish time: `FreshnessPolicy::POLLED.classify(now - polled_at, None)`.
/// A `polled_at` after `now` counts as age zero.
#[must_use]
pub fn frame_badge(polled_at_ns: i64, now_ns: i64) -> FreshnessBadge {
    let age_ns = (i128::from(now_ns) - i128::from(polled_at_ns)).max(0);
    let age = Duration::from_nanos(u64::try_from(age_ns).unwrap_or(u64::MAX));
    FreshnessPolicy::POLLED.classify(age, None)
}
