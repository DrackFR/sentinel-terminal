//! Explicit freshness badges for every live/delayed surface (Rule D5), and the
//! per-topic [`FreshnessPolicy`] the DataHub uses to classify them.

use std::fmt;
use std::time::Duration;

use crate::error::CoreError;

/// Freshness badge: `A`, `L`, `S`/`STALE`, `*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FreshnessBadge {
    /// `A`: live, age < 60 s.
    Live,
    /// `L`: delayed short, 1 to 20 minutes.
    DelayedShort,
    /// `S` / `STALE`: obsolete data.
    Stale,
    /// `*`: delayed end-of-day data.
    DelayedEod,
}

impl FreshnessBadge {
    /// Upper bound (exclusive) of [`FreshnessBadge::Live`].
    pub const LIVE_MAX: Duration = Duration::from_secs(60);
    /// Upper bound (inclusive) of [`FreshnessBadge::DelayedShort`].
    pub const DELAYED_SHORT_MAX: Duration = Duration::from_secs(20 * 60);
    /// Stream-silence threshold shared by the SPEC-0006 watchdog and the SPEC-0007 supervisor.
    pub const STREAM_SILENCE_STALE_AFTER: Duration = Duration::from_secs(30);

    /// Severity rank: `Live(0) < DelayedShort(1) < DelayedEod(2) < Stale(3)`.
    #[must_use]
    pub const fn severity(self) -> u8 {
        match self {
            Self::Live => 0,
            Self::DelayedShort => 1,
            Self::DelayedEod => 2,
            Self::Stale => 3,
        }
    }

    /// The more severe of the two badges (ties keep `self`).
    #[must_use]
    pub const fn worst(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }

    /// Deterministic badge for a data age. EOD sources always yield `*`.
    #[must_use]
    pub fn from_age(age: Duration, is_eod: bool) -> Self {
        if is_eod {
            Self::DelayedEod
        } else if age < Self::LIVE_MAX {
            Self::Live
        } else if age <= Self::DELAYED_SHORT_MAX {
            Self::DelayedShort
        } else {
            Self::Stale
        }
    }

    /// Single-glyph badge: `A`, `L`, `S` or `*`.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Live => "A",
            Self::DelayedShort => "L",
            Self::Stale => "S",
            Self::DelayedEod => "*",
        }
    }

    /// Long label (`STALE` spelled out for the obsolete badge).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stale => "STALE",
            other => other.symbol(),
        }
    }
}

impl fmt::Display for FreshnessBadge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

/// Per-topic freshness policy (Rule D5). Age semantics and stream-silence semantics are
/// separate: `data_age` is the delivery delay of the last data payload, `silence` the time
/// since the last receipt of any envelope of the topic (meaning fixed by SPEC-0006 §4.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FreshnessPolicy {
    /// `Live` iff `data_age < live_max`.
    pub live_max: Duration,
    /// `DelayedShort` iff `live_max <= data_age <= delayed_short_max`.
    pub delayed_short_max: Duration,
    /// `Stale` iff `silence > silence_stale_after` (`None` = no silence rule).
    pub silence_stale_after: Option<Duration>,
    /// Always `DelayedEod` unless the silence rule fires.
    pub is_eod: bool,
}

impl FreshnessPolicy {
    /// Streaming topics: 60 s / 20 min / `Some(30 s)` / not EOD.
    pub const STREAMING: Self = Self {
        live_max: FreshnessBadge::LIVE_MAX,
        delayed_short_max: FreshnessBadge::DELAYED_SHORT_MAX,
        silence_stale_after: Some(FreshnessBadge::STREAM_SILENCE_STALE_AFTER),
        is_eod: false,
    };
    /// Polled topics: 60 s / 20 min / no silence rule / not EOD.
    pub const POLLED: Self = Self {
        live_max: FreshnessBadge::LIVE_MAX,
        delayed_short_max: FreshnessBadge::DELAYED_SHORT_MAX,
        silence_stale_after: None,
        is_eod: false,
    };
    /// End-of-day topics: 60 s / 20 min / no silence rule / EOD.
    pub const END_OF_DAY: Self = Self {
        live_max: FreshnessBadge::LIVE_MAX,
        delayed_short_max: FreshnessBadge::DELAYED_SHORT_MAX,
        silence_stale_after: None,
        is_eod: true,
    };

    /// Classifies a topic:
    ///
    /// 1. `silence_stale_after = Some(l)` and `silence = Some(s)` with `s > l` → `Stale`.
    /// 2. Otherwise: `is_eod` → `DelayedEod`; `data_age < live_max` → `Live`;
    ///    `data_age <= delayed_short_max` → `DelayedShort`; else `Stale`.
    #[must_use]
    pub fn classify(&self, data_age: Duration, silence: Option<Duration>) -> FreshnessBadge {
        if let (Some(limit), Some(silent)) = (self.silence_stale_after, silence) {
            if silent > limit {
                return FreshnessBadge::Stale;
            }
        }
        if self.is_eod {
            FreshnessBadge::DelayedEod
        } else if data_age < self.live_max {
            FreshnessBadge::Live
        } else if data_age <= self.delayed_short_max {
            FreshnessBadge::DelayedShort
        } else {
            FreshnessBadge::Stale
        }
    }

    /// Requires `live_max > 0`, `live_max <= delayed_short_max` and
    /// `silence_stale_after != Some(0)`; otherwise [`CoreError::InvalidTopicPolicy`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.live_max.is_zero() {
            return Err(CoreError::InvalidTopicPolicy(
                "freshness live_max must be positive".into(),
            ));
        }
        if self.live_max > self.delayed_short_max {
            return Err(CoreError::InvalidTopicPolicy(
                "freshness live_max must not exceed delayed_short_max".into(),
            ));
        }
        if self.silence_stale_after.is_some_and(|d| d.is_zero()) {
            return Err(CoreError::InvalidTopicPolicy(
                "freshness silence_stale_after must be positive when set".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_exact() {
        let s = Duration::from_secs;
        assert_eq!(
            FreshnessBadge::from_age(Duration::ZERO, false),
            FreshnessBadge::Live
        );
        assert_eq!(FreshnessBadge::from_age(s(59), false), FreshnessBadge::Live);
        assert_eq!(
            FreshnessBadge::from_age(s(60), false),
            FreshnessBadge::DelayedShort
        );
        assert_eq!(
            FreshnessBadge::from_age(s(1200), false),
            FreshnessBadge::DelayedShort
        );
        assert_eq!(
            FreshnessBadge::from_age(s(1201), false),
            FreshnessBadge::Stale
        );
        assert_eq!(
            FreshnessBadge::from_age(s(1), true),
            FreshnessBadge::DelayedEod
        );
        assert_eq!(
            FreshnessBadge::from_age(s(86_400 * 30), true),
            FreshnessBadge::DelayedEod
        );
    }

    const POLICIES: [FreshnessPolicy; 3] = [
        FreshnessPolicy::STREAMING,
        FreshnessPolicy::POLLED,
        FreshnessPolicy::END_OF_DAY,
    ];
    const BOUNDARY_AGES: [u64; 6] = [0, 59, 60, 1200, 1201, 2_592_000];

    #[test]
    fn stream_silence_threshold_is_thirty_seconds() {
        assert_eq!(
            FreshnessBadge::STREAM_SILENCE_STALE_AFTER,
            Duration::from_secs(30)
        );
        let s = Duration::from_secs;
        let streaming = FreshnessPolicy::STREAMING;
        assert_eq!(streaming.classify(s(1), Some(s(31))), FreshnessBadge::Stale);
        assert_eq!(streaming.classify(s(1), Some(s(30))), FreshnessBadge::Live);
        assert_eq!(streaming.classify(s(1), None), FreshnessBadge::Live);
        // Polled and EOD topics have no silence rule.
        assert_eq!(
            FreshnessPolicy::POLLED.classify(s(1), Some(s(3600))),
            FreshnessBadge::Live
        );
        assert_eq!(
            FreshnessPolicy::END_OF_DAY.classify(s(1), Some(s(3600))),
            FreshnessBadge::DelayedEod
        );
    }

    #[test]
    fn constants_are_built_from_the_badge_thresholds() {
        for p in POLICIES {
            assert_eq!(p.live_max, FreshnessBadge::LIVE_MAX);
            assert_eq!(p.delayed_short_max, FreshnessBadge::DELAYED_SHORT_MAX);
            assert!(p.validate().is_ok());
        }
        assert_eq!(
            FreshnessPolicy::STREAMING.silence_stale_after,
            Some(FreshnessBadge::STREAM_SILENCE_STALE_AFTER)
        );
        assert_eq!(FreshnessPolicy::POLLED.silence_stale_after, None);
        let eod: Vec<bool> = POLICIES.iter().map(|p| p.is_eod).collect();
        assert_eq!(eod, [false, false, true]);
    }

    #[test]
    fn classify_matches_from_age_when_the_silence_rule_does_not_fire() {
        let quiet = [
            None,
            Some(Duration::ZERO),
            Some(FreshnessBadge::STREAM_SILENCE_STALE_AFTER),
        ];
        for p in POLICIES {
            for age in BOUNDARY_AGES.map(Duration::from_secs) {
                for silence in quiet {
                    assert_eq!(
                        p.classify(age, silence),
                        FreshnessBadge::from_age(age, p.is_eod),
                        "{p:?} age={age:?} silence={silence:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn severity_order_and_worst() {
        use FreshnessBadge::{DelayedEod, DelayedShort, Live, Stale};
        let ordered = [Live, DelayedShort, DelayedEod, Stale];
        let ranks: Vec<u8> = ordered.iter().map(|b| b.severity()).collect();
        assert_eq!(ranks, [0, 1, 2, 3]);
        for a in ordered {
            for b in ordered {
                let w = a.worst(b);
                assert_eq!(w.severity(), a.severity().max(b.severity()));
                assert_eq!(w, b.worst(a), "commutative for {a:?}/{b:?}");
            }
            assert_eq!(a.worst(a), a);
        }
        assert_eq!(Live.worst(Stale), Stale);
        assert_eq!(DelayedEod.worst(DelayedShort), DelayedEod);
    }

    #[test]
    fn policy_validation() {
        let s = Duration::from_secs;
        let base = FreshnessPolicy::POLLED;
        let bad = [
            FreshnessPolicy {
                live_max: Duration::ZERO,
                ..base
            },
            FreshnessPolicy {
                live_max: s(61),
                delayed_short_max: s(60),
                ..base
            },
            FreshnessPolicy {
                silence_stale_after: Some(Duration::ZERO),
                ..base
            },
        ];
        for p in bad {
            assert!(
                matches!(p.validate(), Err(CoreError::InvalidTopicPolicy(_))),
                "{p:?}"
            );
        }
        let equal_bounds = FreshnessPolicy {
            live_max: s(60),
            delayed_short_max: s(60),
            ..base
        };
        assert!(equal_bounds.validate().is_ok());
    }

    #[test]
    fn glyphs() {
        assert_eq!(FreshnessBadge::Live.symbol(), "A");
        assert_eq!(FreshnessBadge::DelayedShort.symbol(), "L");
        assert_eq!(FreshnessBadge::Stale.symbol(), "S");
        assert_eq!(FreshnessBadge::Stale.label(), "STALE");
        assert_eq!(FreshnessBadge::DelayedEod.to_string(), "*");
    }
}
