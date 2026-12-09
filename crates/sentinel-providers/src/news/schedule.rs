//! Deterministic poll scheduling (SPEC-0032 §4.9.2). Pure; the host owns the timer (X-26).

use std::time::Duration;

use super::identity::sha256;
use super::state::NewsCursor;

/// Largest effective base interval (one day).
pub const MAX_INTERVAL: Duration = Duration::from_secs(86_400);
/// Largest backoff exponent (`× 4`).
pub const MAX_BACKOFF_EXPONENT: u32 = 2;
/// Jitter modulus in seconds.
pub const JITTER_SECS: u32 = 30;

/// Deterministic per-provider jitter: `u32::from_be_bytes(SHA-256(provider)[0..4]) % 30` s.
#[must_use]
pub fn jitter_secs(provider: &str) -> u32 {
    let digest = sha256(&[provider.as_bytes()]);
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % JITTER_SECS
}

/// `interval_eff = clamp(configured, min, 86_400 s) * 2^min(consecutive_failures, 2)`;
/// `next = (last_attempt or now) + interval_eff + jitter`.
#[must_use]
pub fn effective_interval(
    configured: Duration,
    min: Duration,
    consecutive_failures: u32,
) -> Duration {
    // `max` then `min` (not `clamp`): a `min` above one day still yields one day.
    let base = configured.max(min).min(MAX_INTERVAL);
    base * (1u32 << consecutive_failures.min(MAX_BACKOFF_EXPONENT))
}

/// Next due instant (UTC ns) of one cursor.
#[must_use]
pub fn next_due(cursor: &NewsCursor, configured: Duration, min: Duration, now_ns: i64) -> i64 {
    let interval = effective_interval(configured, min, cursor.consecutive_failures);
    let start = cursor.last_attempt_ns.unwrap_or(now_ns);
    let step =
        interval.as_nanos() + u128::from(jitter_secs(cursor.provider.as_str())) * 1_000_000_000;
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    start.saturating_add(step)
}
