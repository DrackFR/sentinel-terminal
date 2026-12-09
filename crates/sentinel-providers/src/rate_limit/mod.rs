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
//! # Scheduling model
//!
//! Every strategy is a *virtual scheduler*: a reservation gets an absolute release
//! slot from the strategy's theoretical arrival time (`tat`). The continuous token
//! bucket is the GCRA with one cell per token (`1 / rate`) and a tolerance of
//! `capacity / rate` (a bucket of level `L` at time `t` is `tat = t + (capacity - L) /
//! rate`), so both share one exact, integer-nanosecond implementation.
//!
//! # 429 blocks keep the pacing (section 4.2)
//!
//! [`RateLimiter::acquire`] registers every reservation that has to wait. Whenever
//! [`RateLimiter::on_throttled`] sets or extends the block deadline `D`, every
//! outstanding reservation (queued, sleeping, or made during the block) is re-laid in
//! FIFO order against the **active** strategy, starting from exactly one cell/token of
//! credit at `D`: `N` queued permits leave at `D, D + T, D + 2T, ...` (GCRA / pacer
//! spacing) or as the bucket refills their individual costs. A slot never moves
//! earlier, and a block that lifts before the queued slots leaves them untouched.
//! Reservations made later are scheduled after the re-laid chain.
//!
//! Rule S2: the internal `std::sync::Mutex` only guards tiny synchronous
//! arithmetic; the release slot is computed under the lock and slept on *after* it is
//! released, so no lock is ever held across an `.await`.
//!
//! Time uses `tokio::time::Instant`, so tests are deterministic under
//! `tokio::time::pause`.
//!
//! # Multi-window limits (SPEC-0028 §4.2.6)
//!
//! [`CompositeLimiter`] holds one GCRA cell per [`Window`] (`cell = per / max`,
//! `tolerance = burst * cell`, integer nanoseconds). A reservation takes the latest of
//! every window's earliest slot and commits every window at that slot, so a window is
//! never charged at a slot it did not grant. [`RateLimiter::from_profile_with_windows`]
//! adds such windows to a `provider.toml` limiter (the union of §4.2.7); the 429
//! re-pacing of the module docs moves only the primary strategy's slots (later), so
//! the extra windows stay charged at the slots they granted.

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
/// Arithmetic guard for server-supplied `Retry-After` values (366 days). It only keeps
/// instant arithmetic in range; it is not a policy cap on legitimate values.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(366 * 86_400);
/// Rolling latency window of the adaptive pacer.
const LATENCY_WINDOW: usize = 64;
/// Minimum samples before the adaptive pacer reacts.
const LATENCY_MIN_SAMPLES: usize = 8;
/// Maximum pacing multiplier of the adaptive pacer.
const MAX_MULTIPLIER: u32 = 64;
/// Saturation horizon for instant arithmetic (~100 years).
const FAR_FUTURE: Duration = Duration::from_secs(100 * 365 * 86_400);

/// Pure exponential backoff: `50 ms * 2^attempt * (1 + 0.5 * jitter)`, capped.
///
/// `jitter` is clamped to `[0, 1]`; `jitter = 0.0` yields the exact 50/100/200 ms ladder.
#[must_use]
pub fn backoff_with_jitter(attempt: u32, jitter: f64) -> Duration {
    let exp = BACKOFF_BASE.saturating_mul(1u32 << attempt.min(16));
    let j = if jitter.is_finite() {
        jitter.clamp(0.0, 1.0)
    } else {
        0.0
    };
    exp.mul_f64(1.0 + 0.5 * j).min(BACKOFF_CAP)
}

/// `t + d`, saturating far in the future instead of panicking on overflow.
fn after(t: Instant, d: Duration) -> Instant {
    t.checked_add(d)
        .or_else(|| t.checked_add(FAR_FUTURE))
        .unwrap_or(t)
}

fn max_instant(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (x, None) => x,
        (None, y) => y,
    }
}

#[derive(Debug)]
struct AdaptiveState {
    threshold: Duration,
    window: VecDeque<Duration>,
}

/// Emission time charged per unit of cost.
#[derive(Debug, Clone, Copy)]
enum Cell {
    /// GCRA: a fixed interval per request unit.
    Fixed(Duration),
    /// Token bucket: `1 / rate` seconds per token (rounded to the nanosecond).
    PerToken(f64),
}

impl Cell {
    fn of(self, cost: u32) -> Duration {
        match self {
            Self::Fixed(interval) => interval.saturating_mul(cost),
            Self::PerToken(rate) => nanos_f64(f64::from(cost) * 1e9 / rate),
        }
    }
}

/// Non-negative nanoseconds (rounded) as a `Duration`; saturates instead of panicking.
fn nanos_f64(ns: f64) -> Duration {
    if ns.is_finite() && ns > 0.0 {
        // `as` saturates for out-of-range floats.
        Duration::from_nanos(ns.round() as u64)
    } else if ns.is_nan() || ns <= 0.0 {
        Duration::ZERO
    } else {
        Duration::MAX
    }
}

#[derive(Debug)]
enum Strategy {
    /// GCRA virtual scheduling; also the continuous token bucket (see module docs).
    Gcra {
        cell: Cell,
        tolerance: Duration,
        /// Bucket capacity: a single reservation may not exceed it.
        max_cost: Option<u32>,
    },
    /// Start-to-start spacing of `base * multiplier` (sequential and adaptive).
    Spaced {
        base: Duration,
        multiplier: u32,
        adaptive: Option<AdaptiveState>,
    },
}

impl Strategy {
    /// One reservation arriving at `arrival` on top of `tat`: `(release slot, new tat)`.
    fn step(&self, tat: Option<Instant>, arrival: Instant, cost: u32) -> (Instant, Instant) {
        match self {
            Self::Gcra {
                cell, tolerance, ..
            } => {
                let base = tat.map_or(arrival, |t| t.max(arrival));
                let new_tat = after(base, cell.of(cost));
                let slot = new_tat
                    .checked_sub(*tolerance)
                    .map_or(arrival, |earliest| earliest.max(arrival));
                (slot, new_tat)
            }
            Self::Spaced {
                base, multiplier, ..
            } => {
                let slot = tat.map_or(arrival, |t| t.max(arrival));
                (slot, after(slot, base.saturating_mul(*multiplier)))
            }
        }
    }

    /// Theoretical arrival time right after a block lifting at `deadline`: exactly one
    /// cell (GCRA), one token (bucket) or one start (pacer) of credit at the deadline,
    /// no burst.
    fn restart_at(&self, deadline: Instant) -> Instant {
        match self {
            Self::Gcra {
                cell, tolerance, ..
            } => after(deadline, tolerance.saturating_sub(cell.of(1))),
            Self::Spaced { .. } => deadline,
        }
    }
}

/// A reservation registered by [`RateLimiter::acquire`] that is still waiting.
#[derive(Debug)]
struct Pending {
    id: u64,
    cost: u32,
    /// Arrival used for the current slot (never earlier than an active block).
    arrival: Instant,
    /// Current release slot; only ever moves later.
    slot: Instant,
    /// Strategy `tat` this reservation was stepped from.
    tat_before: Option<Instant>,
}

/// Unit counted by a [`Window`] (SPEC-0028 §4.2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitUnit {
    /// One unit per request, whatever its cost.
    Request,
    /// Venue weight (Hyperliquid): the request cost.
    Weight,
    /// Distinct symbols (Tiingo): the request cost.
    Symbol,
    /// Mapping jobs (OpenFIGI): the request cost.
    Job,
}

/// One rate window: `max` units per `per`, allowing `burst` units back to back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Units per window.
    pub max: u32,
    /// Window length.
    pub per: Duration,
    /// Units allowed back to back.
    pub burst: u32,
    /// What one unit counts.
    pub unit: LimitUnit,
}

/// GCRA state of one window.
#[derive(Debug, Clone)]
struct WindowCell {
    cell: Duration,
    tolerance: Duration,
    unit: LimitUnit,
    tat: Option<Instant>,
}

impl WindowCell {
    fn new(w: &Window) -> Result<Self, ProviderError> {
        if w.max == 0 || w.per.is_zero() || w.burst == 0 {
            return Err(invalid("window max, per and burst must be positive"));
        }
        let cell = w.per / w.max;
        Ok(Self {
            cell,
            tolerance: cell.saturating_mul(w.burst),
            unit: w.unit,
            tat: None,
        })
    }

    /// Units charged for a reservation of `cost`.
    fn units(&self, cost: u32) -> u32 {
        match self.unit {
            LimitUnit::Request => 1,
            LimitUnit::Weight | LimitUnit::Symbol | LimitUnit::Job => cost,
        }
    }

    /// Earliest slot `>= arrival` this window grants.
    fn earliest(&self, arrival: Instant, cost: u32) -> Instant {
        let base = self.tat.map_or(arrival, |t| t.max(arrival));
        let new_tat = after(base, self.cell.saturating_mul(self.units(cost)));
        new_tat
            .checked_sub(self.tolerance)
            .map_or(arrival, |earliest| earliest.max(arrival))
    }

    /// Charges the window with `slot` as the arrival.
    fn commit(&mut self, slot: Instant, cost: u32) {
        let base = self.tat.map_or(slot, |t| t.max(slot));
        self.tat = Some(after(base, self.cell.saturating_mul(self.units(cost))));
    }
}

/// Earliest slot `>= arrival` granted by every window, after which all are charged.
fn reserve_windows(windows: &mut [WindowCell], arrival: Instant, cost: u32) -> Instant {
    let slot = windows
        .iter()
        .map(|w| w.earliest(arrival, cost))
        .max()
        .unwrap_or(arrival);
    for w in windows.iter_mut() {
        w.commit(slot, cost);
    }
    slot
}

/// Multi-window limiter (SPEC-0028 §4.2.6). Cheaply cloneable; clones share state.
#[derive(Debug, Clone)]
pub struct CompositeLimiter {
    windows: Arc<Mutex<Vec<WindowCell>>>,
    spec: Arc<[Window]>,
}

impl CompositeLimiter {
    /// Limiter enforcing every window at once. At least one window is required.
    pub fn new(windows: &[Window]) -> Result<Self, ProviderError> {
        if windows.is_empty() {
            return Err(invalid("a composite limiter needs at least one window"));
        }
        let cells = windows
            .iter()
            .map(WindowCell::new)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            windows: Arc::new(Mutex::new(cells)),
            spec: windows.into(),
        })
    }

    /// The configured windows.
    #[must_use]
    pub fn windows(&self) -> &[Window] {
        &self.spec
    }

    /// Reserves `cost` units now and returns how long to wait before proceeding.
    pub fn reserve(&self, cost: u32) -> Result<Duration, ProviderError> {
        if cost == 0 {
            return Err(invalid("cost must be at least 1"));
        }
        let now = Instant::now();
        let slot = {
            let mut cells = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
            reserve_windows(&mut cells, now, cost)
        };
        Ok(slot.saturating_duration_since(now))
    }

    /// Reserves `cost` units and sleeps (without holding any lock) until the slot.
    /// Returns the time waited.
    pub async fn acquire(&self, cost: u32) -> Result<Duration, ProviderError> {
        let wait = self.reserve(cost)?;
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        Ok(wait)
    }
}

#[derive(Debug)]
struct State {
    strategy: Strategy,
    /// Extra policy windows charged together with the strategy (SPEC-0028 §4.2.7).
    extra: Vec<WindowCell>,
    /// Configured extra windows (read-only copy for inspection).
    extra_spec: Vec<Window>,
    /// Theoretical arrival time after the last reservation (`None` = fresh).
    tat: Option<Instant>,
    blocked_until: Option<Instant>,
    consecutive_429: u32,
    /// Waiting `acquire` reservations, FIFO (ascending `id`).
    pending: VecDeque<Pending>,
    next_id: u64,
}

impl State {
    /// Schedules one reservation: `(arrival, slot, tat_before)`.
    fn schedule(
        &mut self,
        now: Instant,
        cost: u32,
    ) -> Result<(Instant, Instant, Option<Instant>), ProviderError> {
        if let Strategy::Gcra {
            max_cost: Some(max),
            ..
        } = self.strategy
        {
            if cost > max {
                return Err(invalid("cost exceeds bucket capacity"));
            }
        }
        let arrival = self.blocked_until.map_or(now, |b| b.max(now));
        let tat_before = self.tat;
        let (mut slot, mut tat) = self.strategy.step(tat_before, arrival, cost);
        if !self.extra.is_empty() {
            let windows_slot = self
                .extra
                .iter()
                .map(|w| w.earliest(arrival, cost))
                .max()
                .unwrap_or(arrival);
            if windows_slot > slot {
                // Re-step the strategy at the later arrival so it is charged at the
                // slot it actually grants.
                let (s, t) = self.strategy.step(tat_before, windows_slot, cost);
                slot = s.max(windows_slot);
                tat = t;
            }
            for w in &mut self.extra {
                w.commit(slot, cost);
            }
        }
        self.tat = Some(tat);
        Ok((arrival, slot, tat_before))
    }

    /// Re-lays every waiting reservation after a block lifting at `deadline` (FIFO,
    /// active strategy). Idempotent for an unchanged deadline. Slots never move
    /// earlier: each step starts from `>=` its previous `tat` and arrival, and
    /// `step` is monotone in both.
    fn relayout(&mut self, deadline: Instant) {
        let mut tat = Some(self.strategy.restart_at(deadline));
        for p in &mut self.pending {
            let start = max_instant(tat, p.tat_before);
            let arrival = p.arrival.max(deadline);
            let (slot, next) = self.strategy.step(start, arrival, p.cost);
            p.tat_before = start;
            p.arrival = arrival;
            p.slot = slot;
            tat = Some(next);
        }
        self.tat = max_instant(self.tat, tat);
    }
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
    /// Time the caller actually waited for this permit (FIFO queue, pacing and blocks).
    pub waited: Duration,
}

/// Cheaply cloneable handle to one limiter (all clones share state).
#[derive(Debug, Clone)]
pub struct RateLimiter {
    inner: Arc<Inner>,
}

/// Removes a waiting reservation if its `acquire` future is dropped (cancellation).
struct PendingGuard<'a> {
    limiter: &'a RateLimiter,
    id: u64,
    armed: bool,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut st = self.limiter.lock();
            if let Some(idx) = st.pending.iter().position(|p| p.id == self.id) {
                st.pending.remove(idx);
            }
        }
    }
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
                    extra: Vec::new(),
                    extra_spec: Vec::new(),
                    tat: None,
                    blocked_until: None,
                    consecutive_429: 0,
                    pending: VecDeque::new(),
                    next_id: 0,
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
                cell: Cell::Fixed(interval),
                tolerance: interval.saturating_mul(burst),
                max_cost: None,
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
        let cell = Cell::PerToken(refill_per_sec);
        // SPEC-0028 §4.2.5: the tolerance is `capacity` whole (rounded) cells, so the
        // bucket's own grants never overshoot it by a rounding nanosecond.
        let tolerance = cell.of(1).saturating_mul(capacity);
        if tolerance > FAR_FUTURE {
            return Err(invalid("capacity / refill rate is out of range"));
        }
        Ok(Self::build(
            Strategy::Gcra {
                cell,
                tolerance,
                max_cost: Some(capacity),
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

    /// A `provider.toml` limiter plus extra policy windows (the union of SPEC-0028
    /// §4.2.7): a reservation is released only when every window grants it.
    pub fn from_profile_with_windows(
        profile: &RateLimit,
        windows: &[Window],
    ) -> Result<Self, ProviderError> {
        let limiter = Self::from_profile(profile)?;
        let cells = windows
            .iter()
            .map(WindowCell::new)
            .collect::<Result<Vec<_>, _>>()?;
        {
            let mut st = limiter.lock();
            st.extra = cells;
            st.extra_spec = windows.to_vec();
        }
        Ok(limiter)
    }

    /// Extra policy windows of this limiter (empty for a plain profile limiter).
    #[must_use]
    pub fn extra_windows(&self) -> Vec<Window> {
        self.lock().extra_spec.clone()
    }

    /// Whether two handles share the same limiter state.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves `cost` units and returns how long the caller must wait before
    /// proceeding. Synchronous and lock-light: this is the uncontended hot path.
    ///
    /// The reservation is *detached*: it consumes its slot, but its caller cannot be
    /// told about a later 429 block. Production paths use [`RateLimiter::acquire`],
    /// whose waiting reservations are re-paced whenever a block is set or extended.
    pub fn reserve(&self, cost: u32) -> Result<Duration, ProviderError> {
        if cost == 0 {
            return Err(invalid("cost must be at least 1"));
        }
        let now = Instant::now();
        let (_, slot, _) = self.lock().schedule(now, cost)?;
        Ok(slot.saturating_duration_since(now))
    }

    /// Schedules an `acquire`: `None` when it may proceed immediately, otherwise the
    /// id and slot of the registered waiting reservation.
    fn enqueue(&self, now: Instant, cost: u32) -> Result<Option<(u64, Instant)>, ProviderError> {
        let mut st = self.lock();
        let (arrival, slot, tat_before) = st.schedule(now, cost)?;
        if slot <= now {
            return Ok(None);
        }
        let id = st.next_id;
        st.next_id = st.next_id.wrapping_add(1);
        st.pending.push_back(Pending {
            id,
            cost,
            arrival,
            slot,
            tat_before,
        });
        Ok(Some((id, slot)))
    }

    /// Releases reservation `id` if its (possibly re-laid) slot has been reached;
    /// otherwise returns the slot to keep sleeping until.
    ///
    /// Invariant: a pending slot is never inside the block (`schedule` arrives no earlier
    /// than the deadline and `relayout` re-lays every pending slot from it), so reaching
    /// the slot means the block has lifted.
    fn claim(&self, id: u64) -> Option<Instant> {
        let now = Instant::now();
        let mut st = self.lock();
        let idx = st.pending.iter().position(|p| p.id == id)?;
        let slot = st.pending.get(idx).map_or(now, |p| p.slot);
        if slot > now {
            return Some(slot);
        }
        debug_assert!(st.blocked_until.is_none_or(|b| slot >= b));
        st.pending.remove(idx);
        None
    }

    /// Waits (without holding any lock) until a permit is available.
    ///
    /// A waiting reservation stays registered until released, so a 429 block set or
    /// extended while it sleeps re-paces it (see the module docs).
    pub async fn acquire(&self, cost: u32) -> Result<Permit, ProviderError> {
        if cost == 0 {
            return Err(invalid("cost must be at least 1"));
        }
        let queue = match &self.inner.queue {
            Some(sem) => Some(
                Arc::clone(sem)
                    .acquire_owned()
                    .await
                    .map_err(|_| invalid("limiter queue closed"))?,
            ),
            None => None,
        };
        let started = Instant::now();
        let Some((id, mut slot)) = self.enqueue(started, cost)? else {
            return Ok(Permit {
                _queue: queue,
                waited: Duration::ZERO,
            });
        };
        let mut guard = PendingGuard {
            limiter: self,
            id,
            armed: true,
        };
        loop {
            tokio::time::sleep_until(slot).await;
            match self.claim(id) {
                Some(later) => slot = later,
                None => break,
            }
        }
        guard.armed = false;
        Ok(Permit {
            _queue: queue,
            waited: Instant::now().saturating_duration_since(started),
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
            Strategy::Gcra { .. } => 1,
        }
    }

    /// Registers an HTTP 429: blocks the limiter for an exponentially growing,
    /// jittered delay (>= `retry_after` when the server sent one) and returns the
    /// time left until the block lifts.
    ///
    /// The block deadline only ever moves **later** (a shorter, later 429 can never
    /// shorten an outstanding `Retry-After`). Every waiting reservation is then
    /// re-laid against the active strategy from the deadline, so queued, sleeping and
    /// newly made reservations leave the block paced instead of all firing together.
    /// `retry_after` is bounded by [`MAX_RETRY_AFTER`].
    pub fn on_throttled(&self, retry_after: Option<Duration>) -> Duration {
        let jitter: f64 = rand::random();
        let now = Instant::now();
        let mut st = self.lock();
        let delay = backoff_with_jitter(st.consecutive_429, jitter)
            .max(retry_after.unwrap_or(Duration::ZERO).min(MAX_RETRY_AFTER));
        st.consecutive_429 = st.consecutive_429.saturating_add(1);
        let deadline = after(now, delay);
        let deadline = st.blocked_until.map_or(deadline, |b| b.max(deadline));
        st.blocked_until = Some(deadline);
        st.relayout(deadline);
        deadline.saturating_duration_since(now)
    }

    /// Registers a successful call (resets the 429 backoff ladder).
    pub fn on_success(&self) {
        self.lock().consecutive_429 = 0;
    }

    /// Number of registered waiting reservations (tests).
    #[cfg(test)]
    fn pending_len(&self) -> usize {
        self.lock().pending.len()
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
    use tokio::task::JoinHandle;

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
        assert!(
            rl.reserve(11).is_err(),
            "cost above capacity must be rejected"
        );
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
        assert_eq!(
            rl.on_throttled(Some(Duration::from_secs(7))),
            Duration::from_secs(7)
        );
        rl.on_success();
        tokio::time::advance(Duration::from_secs(8)).await;
        let again = rl.on_throttled(None);
        assert!(
            again < MS(75),
            "ladder must restart after success: {again:?}"
        );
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
        assert!(
            !second.is_finished(),
            "second permit must wait for the first"
        );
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
        let fred =
            RateLimiter::from_profile(&p(RateLimitKind::FixedWindow, 120, 60, None)).unwrap();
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

    fn spawn_acquire(rl: &RateLimiter, cost: u32, t0: Instant) -> JoinHandle<Duration> {
        let rl = rl.clone();
        tokio::spawn(async move {
            rl.acquire(cost).await.unwrap();
            Instant::now() - t0
        })
    }

    /// Spawns one waiting `acquire` per cost, in FIFO order.
    async fn queue(rl: &RateLimiter, costs: &[u32], t0: Instant) -> Vec<JoinHandle<Duration>> {
        let mut out = Vec::new();
        for &cost in costs {
            out.push(spawn_acquire(rl, cost, t0));
            tokio::task::yield_now().await;
        }
        out
    }

    async fn release_times(handles: Vec<JoinHandle<Duration>>) -> Vec<Duration> {
        let mut out = Vec::new();
        for h in handles {
            out.push(h.await.unwrap());
        }
        out
    }

    #[tokio::test(start_paused = true)]
    async fn gcra_block_repaces_queued_and_new_permits() {
        // 60/min, burst 1 => T = 1 s.
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        // Two permits queued *before* the block, sleeping until 1 s and 2 s.
        let mut handles = queue(&rl, &[1, 1], t0).await;
        assert_eq!(rl.pending_len(), 2);
        tokio::time::advance(MS(1)).await;
        assert_eq!(
            rl.on_throttled(Some(Duration::from_secs(10))),
            Duration::from_secs(10)
        );
        // Two more permits requested *during* the block.
        handles.extend(queue(&rl, &[1, 1], t0).await);
        assert_eq!(
            release_times(handles).await,
            [MS(10_001), MS(11_001), MS(12_001), MS(13_001)],
            "permits must leave the block one emission interval apart"
        );
        assert_eq!(rl.pending_len(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn bucket_block_repaces_queued_and_new_permits_by_their_cost() {
        // Capacity 2, refill 1 token/s.
        let rl = RateLimiter::token_bucket(2, 1.0).unwrap();
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        rl.acquire(1).await.unwrap(); // bucket empty at t = 0
                                      // Queued before the block: cost 1 (slot 1 s) and cost 2 (slot 3 s).
        let mut handles = queue(&rl, &[1, 2], t0).await;
        tokio::time::advance(MS(1)).await;
        rl.on_throttled(Some(Duration::from_secs(10))); // deadline 10.001 s
                                                        // Requested during the block.
        handles.extend(queue(&rl, &[1, 1], t0).await);
        // One token of credit at the deadline, then every permit waits for the refill
        // of its own cost: +0, +2 s (cost 2), +1 s, +1 s.
        assert_eq!(
            release_times(handles).await,
            [MS(10_001), MS(12_001), MS(13_001), MS(14_001)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn adaptive_block_repaces_with_the_active_cadence() {
        let rl =
            RateLimiter::latency_adaptive(Duration::from_secs(1), Duration::from_secs(1)).unwrap();
        for _ in 0..8 {
            rl.record_latency(Duration::from_secs(3));
        }
        assert_eq!(rl.pacing_multiplier(), 2, "spacing is now 2 s");
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        // Queued before the block: slots 2 s and 4 s.
        let mut handles = queue(&rl, &[1, 1], t0).await;
        tokio::time::advance(MS(1)).await;
        rl.on_throttled(Some(Duration::from_secs(10)));
        handles.extend(queue(&rl, &[1, 1], t0).await);
        assert_eq!(
            release_times(handles).await,
            [MS(10_001), MS(12_001), MS(14_001), MS(16_001)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn reservations_made_during_a_block_are_paced_in_every_mode() {
        let s = Duration::from_secs;
        let gcra = RateLimiter::gcra_fixed_window(60, s(60), 1).unwrap();
        // A full bucket of 5 must not burst at the deadline.
        let bucket = RateLimiter::token_bucket(5, 1.0).unwrap();
        let adaptive = RateLimiter::latency_adaptive(s(1), s(1)).unwrap();
        let sequential = RateLimiter::sequential_burst_one(s(1));
        for rl in [&gcra, &bucket, &adaptive, &sequential] {
            assert_eq!(rl.on_throttled(Some(s(10))), s(10));
            let got: Vec<Duration> = (0..3).map(|_| rl.reserve(1).unwrap()).collect();
            assert_eq!(got, [s(10), s(11), s(12)], "{rl:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn extending_the_block_repaces_sleeping_permits_again() {
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        let handles = queue(&rl, &[1, 1], t0).await; // 1 s, 2 s
        tokio::time::advance(MS(1)).await;
        rl.on_throttled(Some(Duration::from_secs(4))); // deadline 4.001 s
        tokio::time::advance(Duration::from_secs(3)).await; // both now sleep on the block
        rl.on_throttled(Some(Duration::from_secs(5))); // extended to 8.001 s
        assert_eq!(release_times(handles).await, [MS(8_001), MS(9_001)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_block_that_lifts_before_the_queued_slots_moves_nothing() {
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        let t0 = Instant::now();
        rl.acquire(1).await.unwrap();
        let handles = queue(&rl, &[1, 1], t0).await; // 1 s, 2 s
        assert!(rl.on_throttled(None) <= MS(75));
        assert_eq!(release_times(handles).await, [MS(1_000), MS(2_000)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_acquire_unregisters_its_reservation() {
        let rl = RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap();
        rl.acquire(1).await.unwrap();
        let rl2 = rl.clone();
        let waiting = tokio::spawn(async move { rl2.acquire(1).await });
        tokio::task::yield_now().await;
        assert_eq!(rl.pending_len(), 1);
        waiting.abort();
        assert!(waiting.await.is_err());
        assert_eq!(rl.pending_len(), 0);
    }

    #[test]
    fn token_bucket_cells_are_exact_nanoseconds() {
        assert_eq!(Cell::PerToken(5.0).of(6), MS(1_200));
        assert_eq!(Cell::PerToken(100.0).of(1), MS(10));
        assert_eq!(Cell::PerToken(3.0).of(1), Duration::from_nanos(333_333_333));
        assert!(RateLimiter::token_bucket(u32::MAX, 1e-30).is_err());
    }
}
