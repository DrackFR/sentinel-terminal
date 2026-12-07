//! Freshness watchdog (Rule D5, SPEC-0006 §4.2.4).
//!
//! For each topic the broker keeps (a) the receipt instant of the last accepted envelope of
//! any kind, `Status` included, and (b) the delivery delay of the last accepted **data**
//! envelope, `max(0, received_at_ns − payload.timestamp_ns)`. On every cadence tick:
//!
//! - `data_age` = that delivery delay (a `Status` never changes it);
//! - `silence` = `now − (a)`;
//! - badge = `worst(last envelope.freshness, policy.freshness.classify(data_age, silence))`.
//!
//! A topic that never accepted a data envelope, or whose book awaits a resync, is `S`.
//! Every threshold comes from the topic's `FreshnessPolicy`; none is hard-coded here.

use std::time::Duration;

use sentinel_core::{FreshnessBadge, FreshnessPolicy};

/// Freshness-relevant state of one topic, as read by the watchdog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FreshnessView {
    /// `freshness` of the last accepted envelope of the topic (any kind).
    pub last_badge: Option<FreshnessBadge>,
    /// Receipt instant (`WallClock::now()` at acceptance, Unix ns) of the last accepted
    /// envelope of any kind.
    pub last_receipt_ns: Option<i64>,
    /// Delivery delay of the last accepted data envelope.
    pub data_delay: Option<Duration>,
    /// A book topic lost continuity and waits for its next snapshot.
    pub resync_required: bool,
}

/// Nanosecond span between two Unix-ns instants, `0` when `later < earlier`.
#[must_use]
pub fn span(earlier_ns: i64, later_ns: i64) -> Duration {
    let diff = i128::from(later_ns) - i128::from(earlier_ns);
    u64::try_from(diff.max(0)).map_or(Duration::MAX, Duration::from_nanos)
}

/// Effective badge of a topic at `now_ns` under `policy`.
#[must_use]
pub fn effective_badge(
    policy: &FreshnessPolicy,
    view: &FreshnessView,
    now_ns: i64,
) -> FreshnessBadge {
    if view.resync_required {
        return FreshnessBadge::Stale;
    }
    let Some(data_age) = view.data_delay else {
        return FreshnessBadge::Stale;
    };
    let silence = view.last_receipt_ns.map(|receipt| span(receipt, now_ns));
    let classified = policy.classify(data_age, silence);
    view.last_badge
        .map_or(classified, |last| last.worst(classified))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_published_and_resyncing_topics_are_stale() {
        let policy = FreshnessPolicy::STREAMING;
        assert_eq!(
            effective_badge(&policy, &FreshnessView::default(), 0),
            FreshnessBadge::Stale
        );
        let view = FreshnessView {
            last_badge: Some(FreshnessBadge::Live),
            last_receipt_ns: Some(0),
            data_delay: Some(Duration::ZERO),
            resync_required: true,
        };
        assert_eq!(effective_badge(&policy, &view, 0), FreshnessBadge::Stale);
    }

    #[test]
    fn worst_of_envelope_badge_and_policy() {
        let view = FreshnessView {
            last_badge: Some(FreshnessBadge::DelayedShort),
            last_receipt_ns: Some(0),
            data_delay: Some(Duration::ZERO),
            resync_required: false,
        };
        assert_eq!(
            effective_badge(&FreshnessPolicy::STREAMING, &view, 0),
            FreshnessBadge::DelayedShort
        );
    }

    #[test]
    fn span_saturates_at_zero() {
        assert_eq!(span(10, 5), Duration::ZERO);
        assert_eq!(span(5, 10), Duration::from_nanos(5));
        assert_eq!(span(i64::MIN, i64::MAX), Duration::from_nanos(u64::MAX));
    }
}
