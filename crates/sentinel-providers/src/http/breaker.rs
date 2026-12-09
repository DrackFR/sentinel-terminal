//! Per-provider circuit breaker (SPEC-0028 §4.2.2).
//!
//! Only transport errors of a retried kind, 429 and 5xx other than 501/505 count as
//! unhealthy. State sits behind a `std::sync::Mutex` that guards tiny synchronous
//! arithmetic and is never held across `.await` (Rule S2). A half-open probe is
//! represented by a [`BreakerTicket`] whose drop guard releases the probe slot when
//! the outcome is unknown (cancelled future, uncounted error).
//!
//! Idle memory: one `Mutex` plus five words, well under the 1 KiB budget (§5).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// Consecutive unhealthy outcomes that open the breaker.
pub const BREAKER_THRESHOLD: u32 = 5;
/// How long an open breaker fails fast before a probe may run.
pub const BREAKER_COOLDOWN: Duration = Duration::from_secs(60);
/// Smallest `retry_after` reported while the breaker is open or a probe is running.
pub const MIN_RETRY_AFTER: Duration = Duration::from_secs(1);

/// Observable state of a breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakerState {
    /// Requests flow.
    Closed,
    /// Requests fail fast until `until`.
    Open {
        /// Instant at which the next probe may run.
        until: Instant,
    },
    /// The cooldown elapsed: the next caller probes.
    HalfOpen,
}

/// Health read for the host (SPEC-0026 X-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakerSnapshot {
    /// Current state.
    pub state: BreakerState,
    /// Current streak of unhealthy outcomes.
    pub consecutive_unhealthy: u32,
    /// Calls refused without touching the transport.
    pub short_circuited: u64,
    /// Times the breaker opened (including re-opens after a failed probe).
    pub opened_total: u64,
}

/// Effect of one attempt's outcome on the breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 2xx or 3xx: resets the streak; a probe closes the breaker.
    Healthy,
    /// 4xx other than 429, 501 and 505: resets the streak; a probe closes the breaker.
    ResetStreak,
    /// Retried transport kind, 429, 502/503/504 or another 5xx except 501/505.
    Unhealthy,
    /// TLS, invalid URL, saturation, opt-in, policy or limiter refusal: no change.
    NotCounted,
}

impl Verdict {
    /// Verdict of an HTTP status.
    #[must_use]
    pub fn of_status(status: u16) -> Self {
        match status {
            200..=399 => Self::Healthy,
            429 => Self::Unhealthy,
            501 | 505 => Self::ResetStreak,
            500..=599 => Self::Unhealthy,
            _ => Self::ResetStreak,
        }
    }
}

#[derive(Debug, Default)]
struct Inner {
    consecutive: u32,
    open_until: Option<Instant>,
    probe_in_flight: bool,
    short_circuited: u64,
    opened_total: u64,
}

/// One provider's breaker. Share it with `Arc`.
#[derive(Debug, Default)]
pub struct CircuitBreaker {
    inner: Mutex<Inner>,
}

/// Permission to make one attempt. Record its outcome with [`BreakerTicket::record`];
/// dropping it unrecorded counts as [`Verdict::NotCounted`] (a probe slot is released).
#[derive(Debug)]
pub struct BreakerTicket {
    breaker: Arc<CircuitBreaker>,
    probe: bool,
    recorded: bool,
}

impl CircuitBreaker {
    /// A closed breaker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Admits one attempt, or returns the `retry_after` of a fail-fast refusal.
    pub fn try_acquire(self: &Arc<Self>) -> Result<BreakerTicket, Duration> {
        let now = Instant::now();
        let mut st = self.lock();
        let probe = match st.open_until {
            None => false,
            Some(until) if now < until => {
                st.short_circuited += 1;
                return Err(until.saturating_duration_since(now).max(MIN_RETRY_AFTER));
            }
            Some(_) if st.probe_in_flight => {
                st.short_circuited += 1;
                return Err(MIN_RETRY_AFTER);
            }
            Some(_) => {
                st.probe_in_flight = true;
                true
            }
        };
        Ok(BreakerTicket {
            breaker: Arc::clone(self),
            probe,
            recorded: false,
        })
    }

    fn apply(&self, probe: bool, verdict: Verdict) {
        let now = Instant::now();
        let mut st = self.lock();
        if probe {
            st.probe_in_flight = false;
            match verdict {
                Verdict::Healthy | Verdict::ResetStreak => {
                    st.open_until = None;
                    st.consecutive = 0;
                }
                Verdict::Unhealthy => {
                    st.open_until = Some(now + BREAKER_COOLDOWN);
                    st.opened_total += 1;
                }
                Verdict::NotCounted => {}
            }
            return;
        }
        if st.open_until.is_some() {
            // A pre-opening attempt finished late: the probe decides, not this outcome.
            return;
        }
        match verdict {
            Verdict::Healthy | Verdict::ResetStreak => st.consecutive = 0,
            Verdict::Unhealthy => {
                st.consecutive = st.consecutive.saturating_add(1);
                if st.consecutive >= BREAKER_THRESHOLD {
                    st.open_until = Some(now + BREAKER_COOLDOWN);
                    st.opened_total += 1;
                }
            }
            Verdict::NotCounted => {}
        }
    }

    /// Current state and counters.
    #[must_use]
    pub fn snapshot(&self) -> BreakerSnapshot {
        let now = Instant::now();
        let st = self.lock();
        let state = match st.open_until {
            None => BreakerState::Closed,
            Some(until) if now < until => BreakerState::Open { until },
            Some(_) => BreakerState::HalfOpen,
        };
        BreakerSnapshot {
            state,
            consecutive_unhealthy: st.consecutive,
            short_circuited: st.short_circuited,
            opened_total: st.opened_total,
        }
    }
}

impl BreakerTicket {
    /// Whether this ticket is the half-open probe.
    #[must_use]
    pub fn is_probe(&self) -> bool {
        self.probe
    }

    /// Records the attempt's outcome.
    pub fn record(mut self, verdict: Verdict) {
        self.recorded = true;
        self.breaker.apply(self.probe, verdict);
    }
}

impl Drop for BreakerTicket {
    fn drop(&mut self) {
        if !self.recorded {
            self.breaker.apply(self.probe, Verdict::NotCounted);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn status_verdicts_follow_the_table() {
        for s in [200, 204, 301, 304] {
            assert_eq!(Verdict::of_status(s), Verdict::Healthy, "{s}");
        }
        for s in [429, 500, 502, 503, 504, 599] {
            assert_eq!(Verdict::of_status(s), Verdict::Unhealthy, "{s}");
        }
        for s in [400, 401, 403, 404, 410, 451, 501, 505] {
            assert_eq!(Verdict::of_status(s), Verdict::ResetStreak, "{s}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn uncounted_probe_keeps_half_open() {
        let b = Arc::new(CircuitBreaker::new());
        for _ in 0..5 {
            b.try_acquire().unwrap().record(Verdict::Unhealthy);
        }
        tokio::time::advance(BREAKER_COOLDOWN).await;
        let probe = b.try_acquire().unwrap();
        assert!(probe.is_probe());
        assert_eq!(b.try_acquire().unwrap_err(), MIN_RETRY_AFTER);
        probe.record(Verdict::NotCounted);
        assert_eq!(b.snapshot().state, BreakerState::HalfOpen);
        assert!(b.try_acquire().unwrap().is_probe());
    }
}
