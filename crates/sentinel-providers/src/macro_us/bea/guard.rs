//! Rolling 60-second error and byte guard for the BEA Data API (SPEC-0034 §4.8).
//!
//! BEA temporarily disables keys for one hour if they exceed 30 errors/min or 100 MB/min.
//! [`BeaGuard`] enforces half those ceilings locally (`10` errors/min, `50 MiB/min`) and
//! fails closed with `Throttled` before touching the transport.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};

use crate::error::ProviderError;
use crate::official::clock::Clock;

/// Local error ceiling per rolling 60 s window (documented server limit: 30).
pub const BEA_MAX_ERRORS_PER_MIN: u32 = 10;
/// Local received-byte ceiling per rolling 60 s window (documented server limit: 100 MB).
pub const BEA_MAX_BYTES_PER_MIN: u64 = 50 * 1024 * 1024;

const WINDOW: SignedDuration = SignedDuration::from_secs(60);
const BEA_HOST: &str = "apps.bea.gov";

#[derive(Debug, Default)]
struct GuardState {
    errors: VecDeque<Timestamp>,
    bytes: VecDeque<(Timestamp, u64)>,
    bytes_total: u64,
}

impl GuardState {
    fn prune(&mut self, now: Timestamp) {
        let cutoff = now.checked_sub(WINDOW).unwrap_or(Timestamp::MIN);
        while self.errors.front().is_some_and(|&ts| ts <= cutoff) {
            self.errors.pop_front();
        }
        while self.bytes.front().is_some_and(|&(ts, _)| ts <= cutoff) {
            if let Some((_, sz)) = self.bytes.pop_front() {
                self.bytes_total = self.bytes_total.saturating_sub(sz);
            }
        }
    }
}

/// Rolling 60-second error-count and byte-volume guard with injectable [`Clock`].
#[derive(Debug)]
pub struct BeaGuard {
    clock: Arc<dyn Clock>,
    state: Mutex<GuardState>,
}

impl BeaGuard {
    /// Creates a guard backed by `clock`.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            state: Mutex::new(GuardState::default()),
        }
    }

    /// Checks whether a call is permitted right now. Returns `Throttled` with zero
    /// transport calls if either rolling 60-second ceiling has been reached.
    pub fn check(&self) -> Result<(), ProviderError> {
        let now = self.clock.now();
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.prune(now);
        if st.errors.len() >= BEA_MAX_ERRORS_PER_MIN as usize
            || st.bytes_total >= BEA_MAX_BYTES_PER_MIN
        {
            return Err(ProviderError::Throttled {
                host: BEA_HOST.to_owned(),
                retry_after: Duration::from_secs(60),
            });
        }
        Ok(())
    }

    /// Records one BEA error response (non-2xx HTTP status or 2xx body error object).
    pub fn record_error(&self) {
        let now = self.clock.now();
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.prune(now);
        st.errors.push_back(now);
    }

    /// Records received response payload bytes.
    pub fn record_bytes(&self, len: u64) {
        if len == 0 {
            return;
        }
        let now = self.clock.now();
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.prune(now);
        st.bytes.push_back((now, len));
        st.bytes_total = st.bytes_total.saturating_add(len);
    }
}
