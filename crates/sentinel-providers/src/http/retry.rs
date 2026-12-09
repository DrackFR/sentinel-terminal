//! Retry policy of the gateway (SPEC-0028 §4.2.1).
//!
//! Pure configuration and arithmetic; the loop itself lives in `gateway.rs`.

use std::time::Duration;

use rand::RngExt;

/// Default number of retries after an HTTP 429 (unchanged from SPEC-0004).
pub const DEFAULT_MAX_RETRIES: u32 = 4;
/// Default number of retries after a 502/503/504 or a retryable transport failure.
pub const DEFAULT_MAX_RETRIES_TRANSIENT: u32 = 2;
/// Base of the transient exponential backoff.
pub const DEFAULT_BACKOFF_BASE: Duration = Duration::from_millis(500);
/// Default per-call maximum single wait (PersonalBB `RETRY_AFTER_CAP`, Owner Question Q6).
pub const DEFAULT_MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
/// Default elapsed-time budget of one logical request.
pub const DEFAULT_RETRY_BUDGET: Duration = Duration::from_secs(20);
/// Statuses the gateway may retry.
pub const RETRYABLE_STATUSES: [u16; 4] = [429, 502, 503, 504];

/// Retry configuration of one gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after an HTTP 429.
    pub max_retries_throttled: u32,
    /// Retries after 502/503/504 or a retryable [`crate::error::TransportKind`].
    pub max_retries_transient: u32,
    /// Base of the transient backoff: attempt `k` waits `base * 2^k * U`, `U` in `[0.5, 1)`.
    pub backoff_base: Duration,
    /// Largest single wait the gateway sleeps through; a longer one fails fast.
    pub max_wait: Duration,
    /// Elapsed-time budget per logical request ("slow failure is not repeated").
    pub budget: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries_throttled: DEFAULT_MAX_RETRIES,
            max_retries_transient: DEFAULT_MAX_RETRIES_TRANSIENT,
            backoff_base: DEFAULT_BACKOFF_BASE,
            max_wait: DEFAULT_MAX_RETRY_WAIT,
            budget: DEFAULT_RETRY_BUDGET,
        }
    }
}

impl RetryPolicy {
    /// Transient backoff of attempt `attempt` (0-based) for a uniform draw `u`, clamped
    /// to `[0.5, 1)`: `backoff_base * 2^attempt * u`, integer nanoseconds.
    #[must_use]
    pub fn transient_backoff(&self, attempt: u32, u: f64) -> Duration {
        let u = if u.is_finite() {
            u.clamp(0.5, 1.0)
        } else {
            0.5
        };
        let exp = self.backoff_base.saturating_mul(1u32 << attempt.min(16));
        let wait = exp.mul_f64(u);
        // `u < 1` is exclusive: never return the full step.
        if wait >= exp && !exp.is_zero() {
            exp - Duration::from_nanos(1)
        } else {
            wait
        }
    }

    /// Draws a jittered transient backoff from `rng` (`U = 0.5 + 0.5 * r`, `r` in `[0, 1)`).
    pub fn draw_backoff<R: rand::Rng + ?Sized>(&self, attempt: u32, rng: &mut R) -> Duration {
        let r: f64 = rng.random();
        self.transient_backoff(attempt, 0.5 + 0.5 * r)
    }
}

/// Whether `status` is one the gateway may retry.
#[must_use]
pub fn is_retryable_status(status: u16) -> bool {
    RETRYABLE_STATUSES.contains(&status)
}

/// Per-call options (Owner Question Q6: background jobs pass `max_wait: Some(120 s)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestOptions {
    /// Overrides [`RetryPolicy::max_wait`] for this call; `None` keeps the default.
    pub max_wait: Option<Duration>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_spec() {
        let p = RetryPolicy::default();
        assert_eq!(p.max_retries_throttled, 4);
        assert_eq!(p.max_retries_transient, 2);
        assert_eq!(p.backoff_base, Duration::from_millis(500));
        assert_eq!(p.max_wait, Duration::from_secs(10));
        assert_eq!(p.budget, Duration::from_secs(20));
        assert_eq!(RequestOptions::default().max_wait, None);
    }

    #[test]
    fn backoff_bounds_are_half_open() {
        let p = RetryPolicy::default();
        assert_eq!(p.transient_backoff(0, 0.5), Duration::from_millis(250));
        assert!(p.transient_backoff(0, 1.0) < Duration::from_millis(500));
        assert_eq!(p.transient_backoff(1, 0.5), Duration::from_millis(500));
        assert!(p.transient_backoff(1, 0.999_999) < Duration::from_secs(1));
    }
}
