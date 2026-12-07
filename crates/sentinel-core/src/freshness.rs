//! Explicit freshness badges for every live/delayed surface (Rule D5).

use std::fmt;
use std::time::Duration;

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

    #[test]
    fn glyphs() {
        assert_eq!(FreshnessBadge::Live.symbol(), "A");
        assert_eq!(FreshnessBadge::DelayedShort.symbol(), "L");
        assert_eq!(FreshnessBadge::Stale.symbol(), "S");
        assert_eq!(FreshnessBadge::Stale.label(), "STALE");
        assert_eq!(FreshnessBadge::DelayedEod.to_string(), "*");
    }
}
