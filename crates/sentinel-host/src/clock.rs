//! The host clock seam: production reads the system clock; tests inject a fake one
//! through `HostRuntimeBuilder::clock` (never called by `src/main.rs`).

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};

/// Source of the current UTC instant.
pub trait HostClock: Send + Sync + fmt::Debug {
    /// The current instant.
    fn now(&self) -> Timestamp;
}

/// The wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl HostClock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// A settable clock for tests. Each `now()` returns the current value, then advances it
/// by the configured step (zero by default).
#[derive(Debug, Clone)]
pub struct FakeClock {
    inner: Arc<Mutex<(Timestamp, SignedDuration)>>,
}

impl FakeClock {
    /// A clock that reads `at`.
    #[must_use]
    pub fn new(at: Timestamp) -> Self {
        Self {
            inner: Arc::new(Mutex::new((at, SignedDuration::ZERO))),
        }
    }

    /// Sets the time.
    pub fn set(&self, at: Timestamp) {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).0 = at;
    }

    /// Moves the time by `by` (may be negative).
    pub fn advance(&self, by: SignedDuration) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.0 = guard.0.checked_add(by).unwrap_or(guard.0);
    }

    /// Every later `now()` call advances the clock by `step` after reading it.
    pub fn set_step(&self, step: SignedDuration) {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).1 = step;
    }
}

impl HostClock for FakeClock {
    fn now(&self) -> Timestamp {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let now = guard.0;
        guard.0 = guard.0.checked_add(guard.1).unwrap_or(guard.0);
        now
    }
}

/// Adapter so connectors stamp with the host clock.
#[derive(Debug, Clone)]
pub(crate) struct ProviderClock(pub(crate) Arc<dyn HostClock>);

impl sentinel_providers::official::clock::Clock for ProviderClock {
    fn now(&self) -> Timestamp {
        self.0.now()
    }
}

/// RFC 3339 UTC text of an instant.
pub(crate) fn rfc3339(at: Timestamp) -> String {
    at.to_string()
}
