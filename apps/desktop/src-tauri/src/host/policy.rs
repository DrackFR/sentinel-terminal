//! Restart policy of the host supervisor (SPEC-0006 A4.1.3), as pure logic over instants
//! so every rule is tested without processes or sleeps.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

/// Restart backoff steps before jitter.
pub const BACKOFF_STEPS_MS: [u64; 6] = [250, 500, 1_000, 2_000, 5_000, 10_000];
/// Crashes inside [`CRASH_WINDOW`] that trip the breaker.
pub const CRASH_LIMIT: usize = 5;
/// Window of the crash breaker.
pub const CRASH_WINDOW: Duration = Duration::from_secs(60);
/// Health that resets the crash count.
pub const HEALTHY_RESET: Duration = Duration::from_secs(60);
/// Respawn interval while the host reports `host_already_running` (exit 3).
pub const LOCK_RETRY: Duration = Duration::from_secs(1);
/// Budget of consecutive exit-3 respawns before `host_lock_held`.
pub const LOCK_BUDGET: Duration = Duration::from_secs(20);

/// How a host session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEnd {
    /// Exit code 2: configuration or profile refusal.
    ConfigRefused,
    /// Exit code 3: another host holds `host.lock`.
    AlreadyRunning,
    /// Any other exit, a lost connection or heartbeat silence.
    Crash,
}

impl SessionEnd {
    /// Classifies a process exit code (`None`: killed by a signal).
    #[must_use]
    pub fn from_exit_code(code: Option<i32>) -> Self {
        match code {
            Some(2) => Self::ConfigRefused,
            Some(3) => Self::AlreadyRunning,
            _ => Self::Crash,
        }
    }
}

/// What the supervisor does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Respawn after `delay`; state `restarting` with `reason`.
    Respawn {
        delay: Duration,
        reason: &'static str,
    },
    /// Stop; state `faulted` with `reason` until `host_restart()`.
    Fault { reason: &'static str },
}

/// Crash breaker, backoff and the exit-3 budget.
#[derive(Debug, Default)]
pub struct RestartPolicy {
    crashes: VecDeque<Instant>,
    backoff_step: usize,
    lock_since: Option<Instant>,
    ready_since: Option<Instant>,
}

impl RestartPolicy {
    /// A fresh policy.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Crashes currently counted by the breaker.
    #[must_use]
    pub fn crash_count(&self) -> usize {
        self.crashes.len()
    }

    /// `host_restart()`: resets the breaker, the backoff and the exit-3 budget.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The host completed its handshake at `now`.
    pub fn on_ready(&mut self, now: Instant) {
        self.ready_since = Some(now);
        self.lock_since = None;
    }

    /// Next step after a session ended at `now`. `jitter` is a value in `[0, 1)` that
    /// scales the backoff by `0.8 + 0.4 × jitter` (±20 %).
    pub fn on_end(&mut self, end: SessionEnd, now: Instant, jitter: f64) -> Decision {
        let healthy = self
            .ready_since
            .take()
            .is_some_and(|since| now.saturating_duration_since(since) >= HEALTHY_RESET);
        if healthy {
            self.crashes.clear();
            self.backoff_step = 0;
        }
        match end {
            SessionEnd::ConfigRefused => {
                self.lock_since = None;
                Decision::Fault {
                    reason: "host_config_refused",
                }
            }
            SessionEnd::AlreadyRunning => {
                let since = *self.lock_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= LOCK_BUDGET {
                    Decision::Fault {
                        reason: "host_lock_held",
                    }
                } else {
                    Decision::Respawn {
                        delay: LOCK_RETRY,
                        reason: "host_already_running",
                    }
                }
            }
            SessionEnd::Crash => {
                self.lock_since = None;
                self.crashes.push_back(now);
                while self
                    .crashes
                    .front()
                    .is_some_and(|t| now.saturating_duration_since(*t) > CRASH_WINDOW)
                {
                    self.crashes.pop_front();
                }
                if self.crashes.len() >= CRASH_LIMIT {
                    return Decision::Fault {
                        reason: "host_crash_loop",
                    };
                }
                let delay = self.next_backoff(jitter);
                Decision::Respawn {
                    delay,
                    reason: "host_crashed",
                }
            }
        }
    }

    /// Backoff of a connect or handshake failure against a live host (`host_unreachable`):
    /// never counted by the breaker.
    pub fn unreachable_delay(&mut self, jitter: f64) -> Duration {
        self.next_backoff(jitter)
    }

    fn next_backoff(&mut self, jitter: f64) -> Duration {
        let step = BACKOFF_STEPS_MS
            .get(self.backoff_step)
            .copied()
            .unwrap_or(BACKOFF_STEPS_MS[BACKOFF_STEPS_MS.len() - 1]);
        self.backoff_step = (self.backoff_step + 1).min(BACKOFF_STEPS_MS.len() - 1);
        let factor = 0.8 + 0.4 * jitter.clamp(0.0, 1.0);
        Duration::from_millis(step).mul_f64(factor)
    }
}

/// A jitter value in `[0, 1)` from the OS random source (0.5 if it fails).
#[must_use]
pub fn random_jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        return 0.5;
    }
    f64::from(u32::from_le_bytes(bytes)) / (f64::from(u32::MAX) + 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, secs: u64) -> Instant {
        base + Duration::from_secs(secs)
    }

    #[test]
    fn exit_two_faults_without_restart() {
        let mut p = RestartPolicy::new();
        let t = Instant::now();
        assert_eq!(
            p.on_end(SessionEnd::from_exit_code(Some(2)), t, 0.5),
            Decision::Fault {
                reason: "host_config_refused"
            }
        );
    }

    #[test]
    fn five_crashes_within_a_minute_trip_the_breaker() {
        let mut p = RestartPolicy::new();
        let t = Instant::now();
        for i in 0..4 {
            assert!(matches!(
                p.on_end(SessionEnd::Crash, at(t, i * 5), 0.5),
                Decision::Respawn { .. }
            ));
        }
        assert_eq!(
            p.on_end(SessionEnd::Crash, at(t, 20), 0.5),
            Decision::Fault {
                reason: "host_crash_loop"
            }
        );
        p.reset();
        assert_eq!(p.crash_count(), 0);
    }

    #[test]
    fn sixty_seconds_of_health_reset_the_count() {
        let mut p = RestartPolicy::new();
        let t = Instant::now();
        for i in 0..4 {
            let _ = p.on_end(SessionEnd::Crash, at(t, i), 0.5);
        }
        p.on_ready(at(t, 5));
        let _ = p.on_end(SessionEnd::Crash, at(t, 70), 0.5);
        assert_eq!(p.crash_count(), 1);
    }

    #[test]
    fn exit_three_is_retried_for_twenty_seconds_and_never_counts_as_a_crash() {
        let mut p = RestartPolicy::new();
        let t = Instant::now();
        for s in 0..20 {
            assert_eq!(
                p.on_end(SessionEnd::AlreadyRunning, at(t, s), 0.5),
                Decision::Respawn {
                    delay: LOCK_RETRY,
                    reason: "host_already_running"
                }
            );
        }
        assert_eq!(p.crash_count(), 0);
        assert_eq!(
            p.on_end(SessionEnd::AlreadyRunning, at(t, 20), 0.5),
            Decision::Fault {
                reason: "host_lock_held"
            }
        );
        // A lock freed after 6 s: ready resets the exit-3 budget.
        let mut p = RestartPolicy::new();
        let _ = p.on_end(SessionEnd::AlreadyRunning, t, 0.5);
        p.on_ready(at(t, 6));
        assert!(matches!(
            p.on_end(SessionEnd::AlreadyRunning, at(t, 30), 0.5),
            Decision::Respawn { .. }
        ));
        assert_eq!(p.crash_count(), 0);
    }

    #[test]
    fn backoff_follows_the_steps_with_bounded_jitter() {
        let mut p = RestartPolicy::new();
        let t = Instant::now();
        let mut delays = Vec::new();
        for i in 0..4 {
            if let Decision::Respawn { delay, .. } = p.on_end(SessionEnd::Crash, at(t, i), 0.5) {
                delays.push(delay.as_millis());
            }
        }
        assert_eq!(delays, vec![250, 500, 1_000, 2_000]);
        let mut p = RestartPolicy::new();
        let low = p.unreachable_delay(0.0);
        let mut p = RestartPolicy::new();
        let high = p.unreachable_delay(0.999_999);
        assert_eq!(low.as_millis(), 200);
        assert!(high.as_millis() >= 299 && high.as_millis() <= 300);
        let mut p = RestartPolicy::new();
        for _ in 0..50 {
            let _ = p.unreachable_delay(0.5);
        }
        assert_eq!(p.unreachable_delay(0.5).as_millis(), 10_000);
        assert_eq!(p.crash_count(), 0);
    }

    #[test]
    fn jitter_is_in_range() {
        for _ in 0..100 {
            let j = random_jitter();
            assert!((0.0..1.0).contains(&j));
        }
    }
}
