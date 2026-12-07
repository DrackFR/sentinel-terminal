//! Centralized rate limiter (SPEC-0004 section 4.2).
//!
//! Four deterministic strategies behind one [`RateLimiter`] handle:
//!
//! 1. **GCRA fixed window** ([`RateLimiter::gcra_fixed_window`]): exact arrival spacing
//!    (`period / requests`) with an optional burst.
//! 2. **Continuous token bucket** ([`RateLimiter::token_bucket`]): variable per-call
//!    cost (`acquire(cost)`), plus exponential backoff with jitter from 50 ms on
//!    HTTP 429 ([`RateLimiter::on_throttled`]).
//! 3. **Sequential burst-one** ([`RateLimiter::sequential_burst_one`]): strict FIFO,
//!    one request in flight, minimum spacing between starts.
//! 4. **Latency adaptive pacer** ([`RateLimiter::latency_adaptive`]): tracks rolling
//!    p95 latency and steps the pacing interval up/down without any HTTP 429.
//!
//! Rule S2: the internal `std::sync::Mutex` only guards tiny synchronous
//! arithmetic; the delay is computed under the lock and slept on *after* it is
//! released, so no lock is ever held across an `.await`.
//!
//! Time uses `tokio::time::Instant`, so tests are deterministic under
//! `tokio::time::pause`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sentinel_core::{RateLimit, RateLimitKind};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::error::ProviderError;

/// First 429 backoff step.
pub const BACKOFF_BASE: Duration = Duration::from_millis(50);
/// Upper bound of a single backoff step.
pub const BACKOFF_CAP: Duration = Duration::from_secs(30);
/// Rolling latency window of the adaptive pacer.
const LATENCY_WINDOW: usize = 64;
/// Minimum samples before the adaptive pacer reacts.
const LATENCY_MIN_SAMPLES: usize = 8;
/// Maximum pacing multiplier of the adaptive pacer.
const MAX_MULTIPLIER: u32 = 64;

/// Pure exponential backoff: `50 ms * 2^attempt * (1 + 0.5 * jitter)`, capped.
///
/// `jitter` is clamped to `[0, 1]`; `jitter = 0.0` yields the exact 50/100/200 ms ladder.
#[must_use]
pub fn backoff_with_jitter(attempt: u32, jitter: f64) -> Duration {
    let exp = BACKOFF_BASE.saturating_mul(1u32 << attempt.min(16));
    let j = if jitter.is_finite() { jitter.clamp(0.0, 1.0) } else { 0.0 };
    exp.mul_f64(1.0 + 0.5 * j).min(BACKOFF_CAP)
}

#[derive(Debug)]
struct AdaptiveState {
    threshold: Duration,
    window: VecDeque<Duration>,
}

#[derive(Debug)]
enum Strategy {
    Gcra {
        interval: Duration,
        tolerance: Duration,
        tat: Option<Instant>,
    },
    Bucket {
        capacity: f64,
        rate: f64,
        tokens: f64,
        last: Instant,
    },
    Spaced {
        base: Duration,
        multiplier: u32,
        next: Option<Instant>,
        adaptive: Option<AdaptiveState>,
    },
}

#[derive(Debug)]
struct State {
    strategy: Strategy,
    blocked_until: Option<Instant>,
    consecutive_429: u32,
}

#[derive(Debug)]
struct Inner {
    state: Mutex<State>,
    /// `Some` only for `SequentialBurstOne` (FIFO, one in flight).
    queue: Option<Arc<Semaphore>>,
}

/// Held by the caller for the duration of one outbound call. For
/// `SequentialBurstOne` dropping it admits the next queued request.
#[derive(Debug)]
pub struct Permit {
    _queue: Option<OwnedSemaphorePermit>,
    /// Time the caller had to wait for this permit.
    pub waited: Duration,
}

/// Cheaply cloneable handle to one limiter (all clones share state).
#[derive(Debug, Clone)]
pub struct RateLimiter {
    inner: Arc<Inner>,
}

fn invalid(msg: &str) -> ProviderError {
    ProviderError::RateLimit(msg.to_owned())
}

impl RateLimiter {
    fn build(strategy: Strategy, sequential: bool) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    strategy,
                    blocked_until: None,
                    consecutive_429: 0,
                }),
                queue: sequential.then(|| Arc::new(Semaphore::new(1))),
            }),
        }
    }

    /// GCRA fixed window: `requests` per `period`, allowing `burst` back-to-back calls.
    pub fn gcra_fixed_window(
        requests: u32,
        period: Duration,
        burst: u32,
    ) -> Result<Self, ProviderError> {
        if requests == 0 || period.is_zero() || burst == 0 {
            return Err(invalid("requests, period and burst must be positive"));
        }
        let interval = period / requests;
        Ok(Self::build(
            Strategy::Gcra {
                interval,
                tolerance: interval.saturating_mul(burst),
                tat: None,
            },
            false,
        ))
    }

    /// Continuous token bucket holding up to `capacity` tokens, refilled at
    /// `refill_per_sec`. Starts full.
    pub fn token_bucket(capacity: u32, refill_per_sec: f64) -> Result<Self, ProviderError> {
        if capacity == 0 || !refill_per_sec.is_finite() || refill_per_sec <= 0.0 {
            return Err(invalid("capacity and refill rate must be positive"));
        }
        Ok(Self::build(
            Strategy::Bucket {
                capacity: f64::from(capacity),
                rate: refill_per_sec,
                tokens: f64::from(capacity),
                last: Instant::now(),
            },
            false,
        ))
    }

    /// Strict FIFO, `burst = 1`, at least `min_delay` between request starts.
    #[must_use]
    pub fn sequential_burst_one(min_delay: Duration) -> Self {
        Self::build(
            Strategy::Spaced {
                base: min_delay,
                multiplier: 1,
                next: None,
                adaptive: None,
            },
            true,
        )
    }

    /// Spacing pacer that doubles its interval (up to 64x) while the rolling p95
    /// latency exceeds `latency_threshold`, and halves it once p95 recovers below
    /// half the threshold.
    pub fn latency_adaptive(
        base_interval: Duration,
        latency_threshold: Duration,
    ) -> Result<Self, ProviderError> {
        if latency_threshold.is_zero() {
            return Err(invalid("latency threshold must be positive"));
        }
        Ok(Self::build(
            Strategy::Spaced {
                base: base_interval,
                multiplier: 1,
                next: None,
                adaptive: Some(AdaptiveState {
                    threshold: latency_threshold,
                    window: VecDeque::with_capacity(LATENCY_WINDOW),
                }),
            },
            false,
        ))
    }

    /// Builds a limiter from a `provider.toml` `[rate_limit]` profile.
    pub fn from_profile(profile: &RateLimit) -> Result<Self, ProviderError> {
        if profile.requests == 0 || profile.per_seconds == 0 {
            return Err(invalid("requests and per_seconds must be positive"));
        }
        let period = Duration::from_secs(u64::from(profile.per_seconds));
        let interval = period / profile.requests;
        match profile.kind {
            RateLimitKind::FixedWindow => {
                Self::gcra_fixed_window(profile.requests, period, profile.burst.unwrap_or(1))
            }
            RateLimitKind::TokenBucket => Self::token_bucket(
                profile.burst.unwrap_or(profile.requests),
                f64::from(profile.requests) / f64::from(profile.per_seconds),
            ),
            RateLimitKind::SequentialBurstOne => Ok(Self::sequential_burst_one(interval)),
            RateLimitKind::LatencyAdaptive => {
                Self::latency_adaptive(interval, Duration::from_secs(2))
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves `cost` units and returns how long the caller must wait before
    /// proceeding. Synchronous and lock-light: this is the uncontended hot path.
    pub fn reserve(&self, cost: u32) -> Result<Duration, ProviderError> {
        if cost == 0 {
            return Err(invalid("cost must be at least 1"));
        }
        let now = Instant::now();
        let mut st = self.lock();
        let delay = match &mut st.strategy {
            Strategy::Gcra {
                interval,
                tolerance,
                tat,
            } => {
                let base = tat.map_or(now, |t| t.max(now));
                let new_tat = base + interval.saturating_mul(cost);
                *tat = Some(new_tat);
                new_tat
                    .checked_sub(*tolerance)
                    .map_or(Duration::ZERO, |e| e.saturating_duration_since(now))
            }
            Strategy::Bucket {
                capacity,
                rate,
                tokens,
                last,
            } => {
                let cost_f = f64::from(cost);
                if cost_f > *capacity {
                    return Err(invalid("cost exceeds bucket capacity"));
                }
                let elapsed = now.saturating_duration_since(*last).as_secs_f64();
                *tokens = (*tokens + elapsed * *rate).min(*capacity);
                *last = now;
                *tokens -= cost_f;
                if *tokens >= 0.0 {
                    Duration::ZERO
                } else {
                    Duration::from_secs_f64(-*tokens / *rate)
                }
            }
            Strategy::Spaced {
                base,
                multiplier,
                next,
                ..
            } => {
                let start = next.map_or(now, |n| n.max(now));
                *next = Some(start + base.saturating_mul(*multiplier));
                start.saturating_duration_since(now)
            }
        };
        let block = st
            .blocked_until
            .map_or(Duration::ZERO, |b| b.saturating_duration_since(now));
        Ok(delay.max(block))
    }

    /// Waits (without holding any lock) until a permit is available.
    pub async fn acquire(&self, cost: u32) -> Result<Permit, ProviderError> {
        let queue = match &self.inner.queue {
            Some(sem) => Some(
                Arc::clone(sem)
                    .acquire_owned()
                    .await
                    .map_err(|_| invalid("limiter queue closed"))?,
            ),
            None => None,
        };
        let delay = self.reserve(cost)?;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        // A 429 may have extended the block while this permit slept: revalidate
        // against the *current* deadline before returning.
        loop {
            let remaining = self.block_remaining();
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(remaining).await;
        }
        Ok(Permit {
            _queue: queue,
            waited: delay,
        })
    }

    /// Time left until the current 429 block (if any) lifts.
    #[must_use]
    pub fn block_remaining(&self) -> Duration {
        let now = Instant::now();
        self.lock()
            .blocked_until
            .map_or(Duration::ZERO, |b| b.saturating_duration_since(now))
    }

    /// Records the latency of a completed call (feeds the adaptive pacer only).
    pub fn record_latency(&self, latency: Duration) {
        let mut st = self.lock();
        if let Strategy::Spaced {
            multiplier,
            adaptive: Some(ad),
            ..
        } = &mut st.strategy
        {
            if ad.window.len() == LATENCY_WINDOW {
                ad.window.pop_front();
            }
            ad.window.push_back(latency);
            if ad.window.len() < LATENCY_MIN_SAMPLES {
                return;
            }
            let p95 = p95_of(&ad.window);
            if p95 > ad.threshold && *multiplier < MAX_MULTIPLIER {
                *multiplier = (*multiplier * 2).min(MAX_MULTIPLIER);
                ad.window.clear();
            } else if p95 <= ad.threshold / 2 && *multiplier > 1 {
                *multiplier /= 2;
                ad.window.clear();
            }
        }
    }

    /// Current pacing multiplier of the adaptive pacer (`1` for other strategies).
    #[must_use]
    pub fn pacing_multiplier(&self) -> u32 {
        match &self.lock().strategy {
            Strategy::Spaced { multiplier, .. } => *multiplier,
            _ => 1,
        }
    }

    /// Registers an HTTP 429: blocks the limiter for an exponentially growing,
    /// jittered delay (>= `retry_after` when the server sent one) and returns it.
    ///
    /// The block deadline only ever moves **later** (a shorter, later 429 can never
    /// shorten an outstanding `Retry-After`), and the strategy state is rebased onto
    /// the deadline so queued reservations stay paced once the block lifts instead of
    /// all firing together.
    pub fn on_throttled(&self, retry_after: Option<Duration>) -> Duration {
        let jitter: f64 = rand::random();
        let now = Instant::now();
        let mut st = self.lock();
        let delay = backoff_with_jitter(st.consecutive_429, jitter)
            .max(retry_after.unwrap_or(Duration::ZERO));
        st.consecutive_429 = st.consecutive_429.saturating_add(1);
        let deadline = now + delay;
        let deadline = st.blocked_until.map_or(deadline, |b| b.max(deadline));
        st.blocked_until = Some(deadline);
        match &mut st.strategy {
            Strategy::Gcra { tat, .. } => {
                if tat.is_none_or(|t| t < deadline) {
                    *tat = Some(deadline);
                }
            }
            Strategy::Bucket { tokens, last, .. } => {
                if *last < deadline {
                    *last = deadline;
                }
                *tokens = tokens.min(0.0);
            }
            Strategy::Spaced { next, .. } => {
                if next.is_none_or(|n| n < deadline) {
                    *next = Some(deadline);
                }
            }
        }
        deadline.saturating_duration_since(now)
    }

    /// Registers a successful call (resets the 429 backoff ladder).
    pub fn on_success(&self) {
        self.lock().consecutive_429 = 0;
    }
}

/// Nearest-rank p95: the `ceil(0.95 * n)`-th smallest sample (1-based).
fn p95_of(window: &VecDeque<Duration>) -> Duration {
    let mut v: Vec<Duration> = window.iter().copied().collect();
    v.sort_unstable();
    let rank = (95 * v.len()).div_ceil(100).clamp(1, v.len());
    v[rank - 1]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[tokio::test(start_paused = true)]
    async fn gcra_spaces_arrivals_exactly() {
        // FRED: 120 req/min => one request every 500 ms, burst 1.
        let rl = RateLimiter::gcra_fixed_window(120, Duration::from_secs(60), 1).unwrap();
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        assert_eq!(Instant::now() - t0, Duration::ZERO);
        rl.acquire(1).await.unwrap();
        assert_eq!(Instant::now() - t0, MS(500));
        rl.acquire(1).await.unwrap();
        assert_eq!(Instant::now() - t0, MS(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn gcra_burst_allows_back_to_back_then_throttles() {
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 3).unwrap();
        let t0 = Instant::now();
        for _ in 0..3 {
            rl.acquire(1).await.unwrap();
        }
        assert_eq!(Instant::now() - t0, Duration::ZERO);
        rl.acquire(1).await.unwrap();
        assert_eq!(Instant::now() - t0, Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn gcra_idle_time_restores_capacity() {
        let rl = RateLimiter::gcra_fixed_window(120, Duration::from_secs(60), 1).unwrap();
        rl.acquire(1).await.unwrap();
        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(rl.reserve(1).unwrap(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn token_bucket_charges_variable_cost() {
        // capacity 10, refill 5/s.
        let rl = RateLimiter::token_bucket(10, 5.0).unwrap();
        assert_eq!(rl.reserve(4).unwrap(), Duration::ZERO); // 6 left
        assert_eq!(rl.reserve(6).unwrap(), Duration::ZERO); // 0 left
        assert_eq!(rl.reserve(5).unwrap(), Duration::from_secs(1)); // debt 5 => 1 s
        assert!(rl.reserve(11).is_err(), "cost above capacity must be rejected");
        assert!(rl.reserve(0).is_err());
        tokio::time::advance(Duration::from_secs(2)).await;
        // 0 - 5 + 10 = 5 tokens available again.
        assert_eq!(rl.reserve(5).unwrap(), Duration::ZERO);
    }

    #[test]
    fn backoff_ladder_starts_at_50ms_doubles_and_caps() {
        let ladder: Vec<Duration> = (0..4).map(|n| backoff_with_jitter(n, 0.0)).collect();
        assert_eq!(ladder, [MS(50), MS(100), MS(200), MS(400)]);
        assert_eq!(backoff_with_jitter(0, 1.0), MS(75));
        assert_eq!(backoff_with_jitter(40, 1.0), BACKOFF_CAP);
        assert_eq!(backoff_with_jitter(0, f64::NAN), MS(50));
    }

    #[tokio::test(start_paused = true)]
    async fn throttle_blocks_with_growing_jittered_delay_and_resets_on_success() {
        let rl = RateLimiter::token_bucket(100, 100.0).unwrap();
        let d0 = rl.on_throttled(None);
        assert!(d0 >= MS(50) && d0 < MS(75), "{d0:?}");
        let d1 = rl.on_throttled(None);
        assert!(d1 >= MS(100) && d1 < MS(150), "{d1:?}");
        // The limiter is blocked for the last backoff window.
        assert_eq!(rl.reserve(1).unwrap(), d1);
        // Retry-After wins when larger.
        assert_eq!(rl.on_throttled(Some(Duration::from_secs(7))), Duration::from_secs(7));
        rl.on_success();
        tokio::time::advance(Duration::from_secs(8)).await;
        let again = rl.on_throttled(None);
        assert!(again < MS(75), "ladder must restart after success: {again:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn sequential_burst_one_is_fifo_and_spaced() {
        let rl = RateLimiter::sequential_burst_one(Duration::from_secs(40));
        let order = Arc::new(Mutex::new(Vec::new()));
        let t0 = Instant::now();
        let mut handles = Vec::new();
        for i in 0..3u32 {
            let rl = rl.clone();
            let order = Arc::clone(&order);
            handles.push(tokio::spawn(async move {
                let permit = rl.acquire(1).await.unwrap();
                order.lock().unwrap().push((i, Instant::now() - t0));
                drop(permit);
            }));
            // Make sure task i enqueues before task i+1.
            tokio::task::yield_now().await;
        }
        for h in handles {
            h.await.unwrap();
        }
        let got = order.lock().unwrap().clone();
        let secs = Duration::from_secs;
        assert_eq!(got, [(0, secs(0)), (1, secs(40)), (2, secs(80))]);
    }

    #[tokio::test(start_paused = true)]
    async fn sequential_never_overlaps() {
        let rl = RateLimiter::sequential_burst_one(Duration::ZERO);
        let first = rl.acquire(1).await.unwrap();
        let rl2 = rl.clone();
        let second = tokio::spawn(async move { rl2.acquire(1).await.unwrap() });
        tokio::task::yield_now().await;
        assert!(!second.is_finished(), "second permit must wait for the first");
        drop(first);
        second.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn adaptive_pacer_steps_down_on_latency_spike_and_recovers() {
        let rl = RateLimiter::latency_adaptive(MS(100), Duration::from_secs(1)).unwrap();
        assert_eq!(rl.pacing_multiplier(), 1);
        for _ in 0..8 {
            rl.record_latency(Duration::from_secs(3)); // no 429, just slow
        }
        assert_eq!(rl.pacing_multiplier(), 2);
        for _ in 0..8 {
            rl.record_latency(Duration::from_secs(3));
        }
        assert_eq!(rl.pacing_multiplier(), 4);
        // Spacing between starts is now base * 4 = 400 ms.
        rl.reserve(1).unwrap();
        assert_eq!(rl.reserve(1).unwrap(), MS(400));
        for _ in 0..8 {
            rl.record_latency(MS(100));
        }
        assert_eq!(rl.pacing_multiplier(), 2);
        for _ in 0..8 {
            rl.record_latency(MS(100));
        }
        assert_eq!(rl.pacing_multiplier(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn adaptive_pacer_ignores_too_few_samples() {
        let rl = RateLimiter::latency_adaptive(MS(100), Duration::from_secs(1)).unwrap();
        for _ in 0..7 {
            rl.record_latency(Duration::from_secs(9));
        }
        assert_eq!(rl.pacing_multiplier(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn profiles_map_to_strategies() {
        let p = |kind, requests, per_seconds, burst| RateLimit {
            kind,
            requests,
            per_seconds,
            burst,
        };
        let fred = RateLimiter::from_profile(&p(RateLimitKind::FixedWindow, 120, 60, None)).unwrap();
        fred.reserve(1).unwrap();
        assert_eq!(fred.reserve(1).unwrap(), MS(500));
        let seq = RateLimiter::from_profile(&p(RateLimitKind::SequentialBurstOne, 1, 40, Some(1)))
            .unwrap();
        seq.reserve(1).unwrap();
        assert_eq!(seq.reserve(1).unwrap(), Duration::from_secs(40));
        assert!(RateLimiter::from_profile(&p(RateLimitKind::TokenBucket, 0, 1, None)).is_err());
        assert!(RateLimiter::gcra_fixed_window(0, Duration::from_secs(1), 1).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn later_shorter_retry_after_never_shortens_the_block() {
        let rl = RateLimiter::token_bucket(100, 100.0).unwrap();
        assert_eq!(
            rl.on_throttled(Some(Duration::from_secs(10))),
            Duration::from_secs(10)
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        // A fresh 429 with a tiny Retry-After: the 9 s still outstanding must win.
        let remaining = rl.on_throttled(Some(MS(10)));
        assert_eq!(remaining, Duration::from_secs(9));
        assert_eq!(rl.block_remaining(), Duration::from_secs(9));
        assert_eq!(rl.reserve(1).unwrap(), Duration::from_secs(9));
    }

    #[tokio::test(start_paused = true)]
    async fn sleeping_permit_is_revalidated_against_a_new_block() {
        // GCRA 60/min, burst 1: the second permit sleeps 1 s.
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        rl.acquire(1).await.unwrap();
        let t0 = Instant::now();
        let rl2 = rl.clone();
        let pending = tokio::spawn(async move {
            rl2.acquire(1).await.unwrap();
            Instant::now() - t0
        });
        tokio::task::yield_now().await;
        tokio::time::advance(MS(100)).await;
        // 429 with Retry-After 10 s arrives while the permit is asleep.
        rl.on_throttled(Some(Duration::from_secs(10)));
        let done_at = pending.await.unwrap();
        assert_eq!(done_at, MS(10_100), "must wait out the new 10 s block");
    }

    #[tokio::test(start_paused = true)]
    async fn pacing_is_preserved_when_a_block_lifts() {
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        rl.on_throttled(Some(Duration::from_secs(10)));
        let a = rl.reserve(1).unwrap();
        let b = rl.reserve(1).unwrap();
        let c = rl.reserve(1).unwrap();
        assert_eq!(
            (a, b, c),
            (
                Duration::from_secs(10),
                Duration::from_secs(11),
                Duration::from_secs(12)
            ),
            "queued reservations must not all fire at the block deadline"
        );
        let seq = RateLimiter::sequential_burst_one(Duration::from_secs(2));
        seq.on_throttled(Some(Duration::from_secs(10)));
        assert_eq!(seq.reserve(1).unwrap(), Duration::from_secs(10));
        assert_eq!(seq.reserve(1).unwrap(), Duration::from_secs(12));
    }

    #[tokio::test(start_paused = true)]
    async fn p95_uses_nearest_rank_so_a_single_spike_in_twelve_counts() {
        let rl = RateLimiter::latency_adaptive(MS(100), Duration::from_secs(1)).unwrap();
        for _ in 0..11 {
            rl.record_latency(MS(100));
        }
        assert_eq!(rl.pacing_multiplier(), 1);
        rl.record_latency(Duration::from_secs(3)); // 12th sample: rank ceil(11.4) = 12
        assert_eq!(rl.pacing_multiplier(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn fred_profile_never_exceeds_120_starts_in_the_first_minute() {
        let profile: RateLimit = crate::manifest::parse_manifest(crate::manifest::FRED_ALFRED_TOML)
            .unwrap()
            .rate_limit;
        assert_eq!(profile.burst, Some(1));
        let rl = RateLimiter::from_profile(&profile).unwrap();
        let starts = (0..400)
            .filter(|_| rl.reserve(1).unwrap() < Duration::from_secs(60))
            .count();
        assert_eq!(starts, 120);
    }
}
