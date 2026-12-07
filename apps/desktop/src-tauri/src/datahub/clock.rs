//! Wall clock seam of the DataHub (SPEC-0006 §4.2.3).
//!
//! Every freshness decision reads [`WallClock::now`], never `Timestamp::now()` directly, so
//! tests and benches can drive time with [`ManualClock`] (combined with
//! `tokio::time::pause` for the cadence) and stay fully deterministic.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use jiff::Timestamp;

/// Source of the current UTC instant.
pub trait WallClock: Send + Sync {
    /// The current instant.
    fn now(&self) -> Timestamp;
}

/// Production clock: the operating-system UTC time.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl WallClock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Test clock: only moves when told to. Nanosecond resolution, lock-free.
#[derive(Debug)]
pub struct ManualClock {
    nanos: AtomicI64,
}

impl ManualClock {
    /// A clock frozen at `start`. Instants outside the `i64` nanosecond range saturate.
    #[must_use]
    pub fn new(start: Timestamp) -> Self {
        Self {
            nanos: AtomicI64::new(to_ns(start)),
        }
    }

    /// A clock frozen at `unix_ns` nanoseconds since the Unix epoch.
    #[must_use]
    pub const fn from_unix_ns(unix_ns: i64) -> Self {
        Self {
            nanos: AtomicI64::new(unix_ns),
        }
    }

    /// Moves the clock forward (saturating).
    pub fn advance(&self, by: Duration) {
        let step = i64::try_from(by.as_nanos()).unwrap_or(i64::MAX);
        let mut current = self.nanos.load(Ordering::Acquire);
        while let Err(actual) = self.nanos.compare_exchange_weak(
            current,
            current.saturating_add(step),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            current = actual;
        }
    }

    /// Sets the clock to `unix_ns` nanoseconds since the Unix epoch.
    pub fn set_unix_ns(&self, unix_ns: i64) {
        self.nanos.store(unix_ns, Ordering::Release);
    }

    /// Current reading in nanoseconds since the Unix epoch.
    #[must_use]
    pub fn unix_ns(&self) -> i64 {
        self.nanos.load(Ordering::Acquire)
    }
}

impl WallClock for ManualClock {
    fn now(&self) -> Timestamp {
        from_ns(self.unix_ns())
    }
}

/// Nanoseconds since the Unix epoch, saturating to the `i64` range.
#[must_use]
pub fn to_ns(ts: Timestamp) -> i64 {
    let n = ts.as_nanosecond();
    i64::try_from(n).unwrap_or(if n < 0 { i64::MIN } else { i64::MAX })
}

/// Instant for `unix_ns`, clamped to the range `jiff` can represent.
#[must_use]
pub fn from_ns(unix_ns: i64) -> Timestamp {
    Timestamp::from_nanosecond(i128::from(unix_ns)).unwrap_or(if unix_ns < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

/// RFC 3339 UTC rendering of `unix_ns` (e.g. `2026-01-02T03:04:05.000000006Z`).
#[must_use]
pub fn rfc3339_utc(unix_ns: i64) -> String {
    from_ns(unix_ns).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_moves_only_when_told() {
        let clock = ManualClock::from_unix_ns(1_000);
        assert_eq!(to_ns(clock.now()), 1_000);
        clock.advance(Duration::from_millis(16));
        assert_eq!(clock.unix_ns(), 1_000 + 16_000_000);
        clock.set_unix_ns(5);
        assert_eq!(to_ns(clock.now()), 5);
    }

    #[test]
    fn epoch_renders_as_rfc3339_utc() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339_utc(1_767_225_600_000_000_000),
            "2026-01-01T00:00:00Z"
        );
    }

    #[test]
    fn system_clock_is_after_2020() {
        assert!(to_ns(SystemClock.now()) > 1_577_836_800_000_000_000);
    }
}
